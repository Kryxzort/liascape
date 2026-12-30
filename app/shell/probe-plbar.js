// Playlist bar probe — `scripts/test-ui-matrix.sh --probe probe-plbar.js` (the matrix's hermetic stack): the bar's row
// scrolls on the wheel, and the hover survives the gaps between playlist items.
//   bar:wheel        a real wheel over the bar's row scrolls it (the row overflows: a narrow window)
//   bar:wheelReopen  collapse + expand the bar (the row is hidden, kept, then shown again): the wheel still scrolls it
//   bar:gap          pointer on item 1 → the gap → item 2: item 1 stays lifted (and glowing) in the gap, then item 2 takes over
//   bar:leave        pointer off the row: nothing stays lifted, no glow left behind
//   bar:bounce       the bounce on entering + on the item the pointer stops on, none on the items a sweep (fast or slow) passes
//   bar:sweepCost    a sweep forces no layout from script, restyles only the moved items, re-renders only the hovered items
//   bar:shape        the items are 112 px tall, as wide as the Thumbnail shape makes them; fully magnified one rises ~12 px
//                    and the headroom above the items isn't much more than that rise + its clearance
//   bar:shapes       Square vs Widescreen: the bar is equally tall, a neighbour of the magnified item moves the same
//   bar:playPress    Play answers the press itself: "Starting" and its spinner show before the request is even answered (held
//                    back here), until the wallpaper plays; nothing resizes or moves; refused, it ends with the reason said;
//                    motion off it only fades; glow / no-glow, bg-live
//   bar:playResume   Play over what it resumes (no switch, no `program.current`): the state still ends, at once
//   bar:playCold     Play while the player isn't running (the backend starts it again): the bar shows the playlist's item
//                    when it plays, and "Starting" holds until then, never ending on the restarted player's word about
//                    what it brought back
//   bar:heldRead     an answer to the bar's read held back until an edit made after it was asked is saved: the edit stays on the
//                    page, and the next save doesn't post the old value back
//   bar:waitingEdit  a read of the bar while an edit's save still waits: the save goes first, so an answer held back doesn't put
//                    the old value back
//   bar:oldRead:<k>  a read asked before a rename (k: sync = another client's change, pass = the socket back up) and answered
//                    after it: the page's next save still posts the new name
//   bar:lateSave     a save of the bar still on its way when a playlist is renamed: the rename waits until it is in
//   bar:says         an item as a screen reader has it (the accessibility tree): its title as its name, and in its description
//                    that it can be removed and how, a far item (data-far) too; doing what it says removes that item
//   bar:saveFails    an edit whose save fails (a 500): it stays through a read of the bar, is said once it goes on, and is saved
//                    by itself when saves work again; one the backend refuses (a 400) is said and the bar is as last saved
//   dialog:elsewhere a rename refused after the dialog was closed and Settings opened says why there
//   dialog:saveFails a Save Playlist the backend can't do is said on the Library's line, the dialog closed; nothing is listed
//   dialog:loadGone  a playlist deleted elsewhere since the list was read, then loaded: said, the bar as it was, its row gone
//   text:count:<m>   the bar's count (components/EaseNumber.tsx) changes in place, never pops: a step of one rolls (the old number
//                    leaves upwards, the new rises in, in-between opacities; motion off: only a cross-fade, nothing moves), a
//                    jump of four counts through the numbers between without passing either end and the text is only ever the
//                    true number (motion on, motion off, prefers-reduced-motion); picture plbar-text-count-on.png
//   dialog:escape    Escape closes the dialog on top alone, whatever has the focus: the transitions picker, then Playlist settings
//                    under it; Load Playlist, but not from a name being edited, which it leaves first
//   dialog:noEffects the transitions picker when the effects can't be read: said with Retry, Toggle all and Default at rest (they would
//                    save none over the chosen ones); Retry brings the list, the same effects still chosen
//   dialog:rename:<on|off>  Load Playlist's rename, by keys and pointer: the name turns into a field in place (a fade), a taken name
//                    is refused with why and the edit stays, Escape leaves it, Enter saves; the renamed row glides to its place
//                    (motion off: takes it at once); pictures with glow off and the live wallpaper behind the page too
//   dialog:delete:<on|off>  its delete: every row's rename and delete are shown, in their row, and take the pointer; the row
//                    fades out, the ones below close the gap (motion off: at once), the dialog keeps its size; the last one gone,
//                    the empty words fade in; the top bar's Undo, clicked while the dialog still closes, brings each back
//   dialog:close:<on|off|reduced>  every dialog's backdrop (components/ModalBackdrop.tsx), on Save Playlist and Playlist
//                    settings: closing, still mounted, it takes no pointer on any frame; opened again meanwhile it takes it at
//                    once; a double-click that closes one never plays the Library card behind it, a new click there does
// The dock cells (bar:gap … bar:sweepCost, bar:shape) run at Thumbnail shape Square, then again as `<cell>:wide` at
// Widescreen; their magnification thresholds are fractions of the item's measured full magnification.
// Real input events (webContents.sendInputEvent), not synthetic DOM events: :hover and the wheel listener see them as a user's.
// Screenshots: <LIASCAPE_OUT>/plbar-<cell>.png. Exit 1 on any FAIL. LIASCAPE_ONLY = a regex over the cell names.
const { app, BrowserWindow } = require("electron");
const { cellGate } = require("./thermal-gate"); // each cell waits while the system SSD is hot (test-ui-matrix.sh). Guard: scripts/test-lock-thermal.sh
const fs = require("fs");
const cp = require("child_process");
const path = require("path");

const E = process.env;
const U = E.LIASCAPE_URL;
const { withToken, authHeaders } = require("./api-auth"); // the backend's API token (.claude/rules/backend/api.md § Security)
const { SAMPLE, judge, brief, SWAP_SAMPLE, judgeSwap, judgeCount } = require("./motion-off");
const K = JSON.parse(E.LIASCAPE_CLIPS);
const OUT = E.LIASCAPE_OUT;
const ONLY = require("./cell-filter")(E); // --only, and on a parallel stack its share of the cells (cell-filter.js)
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
app.setPath("userData", path.join(OUT, "electron-user-data"));

async function http(method, p, body) {
  const r = await fetch(U + p, { method, headers: authHeaders({ "Content-Type": "application/json" }), body: body === undefined ? undefined : JSON.stringify(body) });
  let json = null; try { json = await r.json(); } catch { /* empty */ }
  return { status: r.status, json };
}
const post = (p, b = {}) => http("POST", p, b);
const getSettings = async () => (await http("GET", "/settings")).json;
async function setSettings(patch) { await post("/settings", { ...(await getSettings()), ...patch }); }

let win;
const js = (code) => win.webContents.executeJavaScript(code);
const page = (code) => js(`(async () => { ${code} })()`);
const row = `document.querySelector(".playlist-bar-row")`;
// each item's lift (the dock transform's translateY; the sortable's own transform is none at rest) + whether a glow is up
const state = () => page(`return { items: [...document.querySelectorAll(".pl-item")].map((e) => { const r = e.getBoundingClientRect();
    const m = new DOMMatrixReadOnly(getComputedStyle(e).transform); return { x: r.x, y: r.y, w: r.width, h: r.height, push: +m.m41.toFixed(2), lift: +m.m42.toFixed(2), mag: +m.m11.toFixed(4) }; }),
  glow: !!document.querySelector(".pl-hover-glow"), glowBox: (() => { const g = document.querySelector(".pl-hover-glow"); if (!g) return null;
    const r = g.getBoundingClientRect(); return { x: r.x, y: r.y, w: r.width, h: r.height }; })(), scroll: ${row}?.scrollLeft ?? null, rowL: ${row}?.getBoundingClientRect().left, rowR: ${row}?.getBoundingClientRect().right, max: ${row} ? ${row}.scrollWidth - ${row}.clientWidth : null };`);
const move = (x, y) => win.webContents.sendInputEvent({ type: "mouseMove", x: Math.round(x), y: Math.round(y) });
const wheel = (x, y, dy) => win.webContents.sendInputEvent({ type: "mouseWheel", x: Math.round(x), y: Math.round(y), deltaX: 0, deltaY: dy, canScroll: true });
async function shot(name) { const img = await win.webContents.capturePage(); fs.writeFileSync(path.join(OUT, `plbar-${name}.png`), img.toPNG()); }

// hooks/useDockLift.ts RISE: how far a fully magnified item's top rises at every shape; CLEAR: the least room between it, at
// its bounce's peak, and the bar header's controls
const RISE = 12, CLEAR = 3;
const SHAPES = [["1:1", ""], ["16:9", ":wide"]]; // Thumbnail shape → the dock cells' name suffix
const DOCK_CELLS = ["bar:shape", "bar:gap", "bar:sweep", "bar:bounce", "bar:continuous", "bar:edge", "bar:headroom", "bar:leave", "bar:sweepCost"];
// at rest, then with the pointer resting on item 2: the items' size, the bar's height, the headroom between the header's
// controls and the items, item 2's full magnification and rise, and how far its right neighbour moves (sideways, up)
async function measure() {
  move(5, 5); await sleep(700);
  await page(`${row}.scrollLeft = 0;`); await sleep(200);
  const h = await page(`const c = [...document.querySelectorAll(".playlist-bar-head > *")].map((e) => e.getBoundingClientRect()).filter((r) => r.width > 0);
    return { ctlBottom: Math.max(...c.map((r) => r.bottom)), barH: document.querySelector(".playlist-bar").getBoundingClientRect().height };`);
  const s0 = await state();
  if (s0.items.length < 3) throw new Error(`only ${s0.items.length} playlist items`);
  const b = s0.items[1];
  move(b.x + b.w / 2, b.y + b.h / 2); await sleep(900);
  const s1 = await state();
  move(5, 5); await sleep(500);
  const n0 = s0.items[2], n1 = s1.items[2];
  return { w: b.w, h: b.h, barH: h.barH, gap: b.y - h.ctlBottom, full: s1.items[1].mag, rise: b.y - s1.items[1].y,
    push: n1.push, nLift: -n1.lift, nRise: n0.y - n1.y };
}

async function wheelScrolls(v, what) {
  // from the row's start, so its first item is on screen (a folded row comes back at the offset it was left at)
  await page(`if (${row}) ${row}.scrollLeft = 0;`); await sleep(100);
  const s0 = await state();
  if (s0.max === null) { v.push(`${what}: no playlist bar row`); return; }
  if (s0.max <= 0) { v.push(`${what}: the row doesn't overflow (max ${s0.max}) — the cell proves nothing`); return; }
  const it = s0.items[0];
  for (let i = 0; i < 4; i++) { wheel(it.x + it.w / 2, it.y + it.h / 2, -120); await sleep(40); }
  await sleep(900);
  const s1 = await state();
  if (!(s1.scroll > 20)) v.push(`${what}: 4 wheel ticks over the row moved it ${s1.scroll} px (max ${s1.max})`);
}

app.whenReady().then(async () => {
  win = new BrowserWindow({ show: true, useContentSize: true, width: 1000, height: 800, webPreferences: { backgroundThrottling: false } });
  const results = [];
  const { listing } = require("./cell-list");
  const cell = async (name, fn) => {
    if (listing(name)) return;
    if (ONLY && !ONLY.test(name)) return;
    await cellGate();
    let v;
    try { v = await fn(); } catch (e) { v = [`ERROR ${e.message}`]; }
    results.push({ name, v });
    console.log(`${v.length ? "FAIL" : "PASS"}  ${name}`);
    for (const x of v) console.log(`        - ${x}`);
    move(5, 5); await sleep(300);
  };
  try {
    await post("/playlist/state", { videoPaths: K, settings: null, name: null });
    await setSettings({ morphs: true, glows: true, isPlaylistBarCollapsed: false, thumbnailAspect: "1:1" });
    await win.loadURL(withToken(U + "/"));
    for (let i = 0; i < 100; i++) { if (await js(`document.querySelectorAll('.pl-item').length`) >= 3) break; await sleep(100); }
    // narrow enough that the bar's items overflow its row (each item is 112 px + a 10 px gap)
    const n = await js(`document.querySelectorAll('.pl-item').length`);
    win.setContentSize(Math.max(260, n * 122 - 160), 800);
    await sleep(800);

    await cell("bar:wheel", async () => { const v = []; await wheelScrolls(v, "on load"); await shot("wheel"); return v; });

    await cell("bar:wheelReopen", async () => {
      const v = [];
      const toggle = `document.querySelector(".playlist-bar-head .mini").click();`;
      await page(toggle); await sleep(900); // the fold plays (hooks/useBarFold.ts), then the row hides
      if (await js(`!!${row}?.offsetParent`)) v.push("the collapse button didn't collapse the bar");
      await page(toggle); await sleep(900);
      const at = await page(`const b = document.querySelector(".playlist-bar"), r = ${row}?.getBoundingClientRect();
        return { fold: b.dataset.fold ?? null, top: r?.top, bottom: r?.bottom, o: ${row} ? getComputedStyle(${row}.parentElement).opacity : null, h: innerHeight };`);
      console.log(`        after collapse + expand: data-fold ${at.fold}, row ${at.top?.toFixed(1)}–${at.bottom?.toFixed(1)} px of ${at.h}, its body's opacity ${at.o}`);
      if (at.fold) v.push(`after collapse + expand: the fold never settled (data-fold="${at.fold}")`);
      await wheelScrolls(v, "after collapse + expand");
      return v;
    });

    // the dock cells at each Thumbnail shape (the items' width follows it; their height, the dock's rise and its bell in item
    // pitches don't)
    const seen = {};
    for (const [aspect, sfx] of SHAPES) {
      if (ONLY && !ONLY.test("bar:shapes") && !DOCK_CELLS.some((c) => ONLY.test(c + sfx))) continue;
      await setSettings({ thumbnailAspect: aspect });
      await win.loadURL(withToken(U + "/")); // the open page doesn't see a /settings POST
      for (let i = 0; i < 100; i++) { if (await js(`document.querySelectorAll('.pl-item').length`) >= 3) break; await sleep(100); }
      win.setContentSize(1000, 800); await sleep(800);
      const g = seen[aspect] = await measure();
      const amt = (m) => (m - 1) / (g.full - 1); // a scale as a fraction of the full magnification

      await cell("bar:shape" + sfx, async () => {
        const v = [], want = 112 * (aspect === "16:9" ? 16 / 9 : 1);
        console.log(`        ${aspect}: items ${g.w.toFixed(1)} × ${g.h.toFixed(1)}, bar ${g.barH.toFixed(1)} px tall, headroom ${g.gap.toFixed(1)} px;`
          + ` full magnification ×${g.full} rises ${g.rise.toFixed(1)} px; its neighbour moves ${g.push} px sideways, lifts ${g.nLift} px (top rises ${g.nRise.toFixed(1)} px)`);
        if (Math.abs(g.h - 112) > 0.5) v.push(`the items are ${g.h.toFixed(1)} px tall (expected 112 at every shape)`);
        if (Math.abs(g.w - want) > 1) v.push(`the items are ${g.w.toFixed(1)} px wide (expected ${want.toFixed(1)} at ${aspect})`);
        if (!(g.full > 1.01)) return [...v, `the item under the pointer didn't magnify (×${g.full}) — proved nothing`];
        if (Math.abs(g.rise - RISE) > 1) v.push(`a fully magnified item rises ${g.rise.toFixed(1)} px (expected ~${RISE} at every shape)`);
        // the rise, its bounce (~13 % more) and CLEAR fit in ~rise + 5; more is headroom nothing uses
        if (g.gap - g.rise > 6) v.push(`${g.gap.toFixed(1)} px of headroom over the items for a ${g.rise.toFixed(1)} px rise (expected ≤ rise + 6)`);
        await shot("shape" + sfx);
        return v;
      });

      await cell("bar:gap" + sfx, async () => {
        const v = [];
        await page(`${row}.scrollLeft = 0;`); await sleep(300);
        let s = await state();
        const [a, b] = s.items;
        if (!a || !b) return ["fewer than 2 playlist items"];
        const y = a.y + a.h / 2;
        move(a.x + a.w / 2, y); await sleep(120); move(a.x + a.w - 4, y); await sleep(350);
        s = await state();
        const big = (i) => amt(i.mag) > 0.6 || (i.mag < 1.001 && i.lift < -3); // magnified — or, motion off, the 2 px fallback can't reach here
        if (!big(s.items[0])) v.push(`on item 1: scale ${s.items[0].mag}, lift ${s.items[0].lift} px (expected magnified)`);
        const gapX = (a.x + a.w + b.x) / 2;
        move(gapX, y); await sleep(350);
        s = await state();
        await shot("gap" + sfx);
        if (!(amt(s.items[0].mag) > 0.5)) v.push(`in the gap item 1 dropped to scale ${s.items[0].mag} (it should stay magnified, ×${g.full} full)`);
        if (!s.glow) v.push("in the gap the hover glow went away");
        else { const g = s.glowBox, i = s.items[0]; const off = Math.max(Math.abs(g.x - i.x), Math.abs(g.y - i.y), Math.abs(g.w - i.w), Math.abs(g.h - i.h));
          if (off > 0.5) v.push(`the glow sits ${off.toFixed(2)} px off item 1 (glow ${JSON.stringify(g)}, item ${JSON.stringify(i)})`); }
        move(b.x + 6, y); await sleep(120); move(b.x + b.w / 2, y); await sleep(350);
        s = await state();
        if (!(amt(s.items[1].mag) > 0.81)) v.push(`on item 2 its scale is ${s.items[1].mag} (expected ~×${g.full})`);
        if (!(amt(s.items[0].mag) < amt(s.items[1].mag) - 0.19)) v.push(`item 1 (${s.items[0].mag}) as magnified as item 2 (${s.items[1].mag}) with the pointer on item 2`);
        return v;
      });

      // a pointer sweep across the bar, ~60 moves/s: frame pacing + long tasks + React commits (the hover must stay smooth)
      await cell("bar:sweep" + sfx, async () => {
        const v = [];
        win.setContentSize(1000, 800); await sleep(800); // every item on screen
        await page(`${row}.scrollLeft = 0;`); await sleep(300);
        const s = await state();
        const W = await js("innerWidth");
        const its = s.items.filter((i) => i.x + i.w < W);
        if (its.length < 3) return ["fewer than 3 items on screen"];
        const y = its[0].y + its[0].h / 2, x0 = its[0].x + 4, x1 = its[its.length - 1].x + its[its.length - 1].w - 4;
        await page(`window.__sw = { gaps: [], long: [], last: 0, on: true, muts: 0 };
          new PerformanceObserver((l) => { for (const e of l.getEntries()) window.__sw.long.push(Math.round(e.duration)); }).observe({ type: "longtask" });
          new MutationObserver((ms) => { window.__sw.muts += ms.length; }).observe(document.body, { subtree: true, attributes: true, childList: true });
          const f = (t) => { const w = window.__sw; if (!w.on) return; if (w.last) w.gaps.push(t - w.last); w.last = t; requestAnimationFrame(f); }; requestAnimationFrame(f);`);
        for (let k = 0; k < 2; k++) for (let i = 0; i <= 60; i++) { const t = k ? 1 - i / 60 : i / 60; move(x0 + (x1 - x0) * t, y); await sleep(16); }
        await sleep(300);
        const r = await page(`const w = window.__sw; w.on = false; const g = w.gaps.slice().sort((a, b) => a - b);
          return { n: g.length, p50: g[Math.floor(g.length * .5)], p95: g[Math.floor(g.length * .95)], max: g[g.length - 1], long: w.long, muts: w.muts };`);
        console.log(`        sweep: ${r.n} frames, p50 ${r.p50?.toFixed(1)} ms, p95 ${r.p95?.toFixed(1)} ms, max ${r.max?.toFixed(1)} ms, long tasks [${r.long}], DOM mutations ${r.muts}`);
        if (r.long.some((d) => d > 50)) v.push(`long tasks during the sweep: [${r.long}] ms`);
        if (r.max > 50) v.push(`a ${r.max.toFixed(0)} ms frame during the sweep`);
        return v;
      });

      // docs/decisions.md § "Bounce the playlist bar's dock only when entering, stopping or leaving": the item the pointer ENTERS on overshoots
      // (its full magnification → above it, then back); the items a sweep passes — fast or slow — don't (critically damped:
      // never past it); the item it STOPS on overshoots again.
      // Every frame's scale per item, sampled in the page.
      await cell("bar:bounce" + sfx, async () => {
        const v = [];
        win.setContentSize(1000, 800); move(5, 5); await sleep(800);
        await page(`${row}.scrollLeft = 0;`); await sleep(300);
        const s = await state();
        const W = await js("innerWidth");
        const its = s.items.filter((i) => i.x + i.w < W);
        if (its.length < 4) return [`only ${its.length} items on screen (need 4)`];
        const y = its[0].y + its[0].h / 2, cx = (i) => its[i].x + its[i].w / 2;
        // the gestures' speeds in item pitches (122 px at Square): the dock's bell is measured in pitches, so a sweep at a fixed
        // px speed would be a slower gesture over wider items, and lag (the bounce on settle) less
        const k = (its[1].x - its[0].x) / 122;
        const rec = (ms) => page(`const els = [...document.querySelectorAll(".pl-item")]; const peak = els.map(() => 1);
          const t0 = performance.now();
          while (performance.now() - t0 < ${ms}) { await new Promise((r) => requestAnimationFrame(r));
            els.forEach((e, i) => { peak[i] = Math.max(peak[i], new DOMMatrixReadOnly(getComputedStyle(e).transform).m11); }); }
          return peak;`);
        // 1. enter onto the first item from outside the row
        let p = rec(700); await sleep(30); move(cx(0), y);
        const enter = await p;
        // 2. a fast sweep (~12 pitches/s) from the first item to the last on screen, then rest there
        const last = its.length - 1;
        p = rec(1400); await sleep(30);
        const n = Math.round((cx(last) - cx(0)) / (25 * k));
        for (let i = 1; i <= n; i++) { move(cx(0) + (cx(last) - cx(0)) * (i / n), y); await sleep(16); }
        const sweep = await p;
        const mids = sweep.slice(1, last); // the items passed (not the start or the stop)
        // 3. a slow drift (~2.5 pitches/s) back to the first item
        await sleep(400);
        const m = Math.round((cx(last) - cx(0)) / (5 * k));
        p = rec(m * 17 + 900); await sleep(30);
        for (let i = 1; i <= m; i++) { move(cx(last) + (cx(0) - cx(last)) * (i / m), y); await sleep(16); }
        const slow = await p;
        const slowMids = slow.slice(1, last);
        // in fractions of the full magnification: a bounce peaks > 3 % past it, a critically damped pass ≤ 1 %
        const pc = (m) => `${(amt(m) * 100).toFixed(1)} %`;
        console.log(`        full ×${g.full}; enter peak ×${enter[0].toFixed(4)} (${pc(enter[0])}); sweep mids peak ×${Math.max(...mids).toFixed(4)} (${pc(Math.max(...mids))}); stop peak ×${sweep[last].toFixed(4)} (${pc(sweep[last])})`);
        if (!(amt(enter[0]) > 1.03)) v.push(`the entered item peaked at ×${enter[0].toFixed(4)} (${pc(enter[0])}) — no bounce on entry (expected > 103 % of ×${g.full})`);
        if (mids.some((m) => amt(m) > 1.01)) v.push(`items passed mid-sweep overshot: peaks ×[${mids.map((m) => m.toFixed(4))}] (expected ≤ ×${g.full})`);
        console.log(`        slow drift mids peak ×${Math.max(...slowMids).toFixed(4)} (${pc(Math.max(...slowMids))})`);
        if (slowMids.some((m) => amt(m) > 1.01)) v.push(`items passed in a slow drift overshot: peaks ×[${slowMids.map((m) => m.toFixed(4))}] (expected ≤ ×${g.full})`);
        if (!(amt(sweep[last]) > 1.03)) v.push(`the item the sweep stopped on peaked at ×${sweep[last].toFixed(4)} (${pc(sweep[last])}) — no bounce on settle`);
        return v;
      });

      // the magnification follows the pointer's position, not the item it's on — the neighbours move while the pointer moves
      // within one item: the pointer on item 2's left quarter, then its right quarter → item 1 / item 3 trade lift
      await cell("bar:continuous" + sfx, async () => {
        const v = [];
        await page(`${row}.scrollLeft = 0;`); await sleep(300);
        let s = await state();
        if (s.items.length < 3) return ["fewer than 3 items"];
        const b = s.items[1], y = b.y + b.h / 2;
        move(b.x + b.w * 0.25, y); await sleep(450);
        const L = (await state()).items.map((i) => amt(i.mag));
        for (let i = 1; i <= 10; i++) { move(b.x + b.w * (0.25 + 0.05 * i), y); await sleep(16); } // slide along the same item
        await sleep(450);
        const R = (await state()).items.map((i) => amt(i.mag));
        const st = await state();
        // amounts: fractions of the full magnification
        const f = (xs) => xs.slice(0, 4).map((x) => x.toFixed(3)).join(" ");
        console.log(`        left quarter: ${f(L)}  right quarter: ${f(R)} (of ×${g.full})`);
        if (!(L[0] > L[2] + 0.125)) v.push(`on item 2's left quarter item 1 (${L[0].toFixed(3)}) isn't magnified more than item 3 (${L[2].toFixed(3)})`);
        if (!(R[2] > R[0] + 0.125)) v.push(`on item 2's right quarter item 3 (${R[2].toFixed(3)}) isn't magnified more than item 1 (${R[0].toFixed(3)})`);
        if (!(L[1] > 0.81 && R[1] > 0.81)) v.push(`item 2 under the pointer magnifies only ${L[1].toFixed(3)} / ${R[1].toFixed(3)} of ×${g.full}`);
        if (Math.abs(L[1] - R[1]) > 0.0625) v.push(`item 2's own magnification differs left vs right (${L[1].toFixed(3)} vs ${R[1].toFixed(3)}): the curve isn't symmetric`);
        return v;
      });

      // the magnified item, at the PEAK of its bounce,
      // stays below the bar header's controls and inside the row (its clip) — sampled every frame through the rise
      // the first item sits at the row's left edge: magnified (the pointer on it) or a magnified neighbour's push must never cut it off
      await cell("bar:edge" + sfx, async () => {
        const v = [];
        move(5, 5); await sleep(600);
        await page(`${row}.scrollLeft = 0;`); await sleep(200);
        let s = await state();
        for (const [k, f] of [[0, 0.3], [1, 0.5]]) {
          const it = s.items[k];
          move(it.x + it.w * f, it.y + it.h / 2); await sleep(600);
          const t = await state();
          const a = t.items[0];
          if (a.x < t.rowL - 0.5) v.push(`pointer on item ${k + 1}: item 1 is cut off at the row's left edge (${a.x.toFixed(1)} < ${t.rowL.toFixed(1)})`);
          s = t;
        }
        await shot("edge" + sfx);
        return v;
      });

      await cell("bar:headroom" + sfx, async () => {
        const v = [];
        move(5, 5); await sleep(700);
        await page(`${row}.scrollLeft = 0;`); await sleep(200);
        const s = await state();
        const it = s.items[1];
        const peak = page(`const el = document.querySelectorAll(".pl-item")[1], rowEl = ${row};
          const ctl = [...document.querySelectorAll(".playlist-bar-head > *")].map((e) => e.getBoundingClientRect()).filter((r) => r.width > 0);
          let top = Infinity; const t0 = performance.now();
          while (performance.now() - t0 < 800) { await new Promise((r) => requestAnimationFrame(r)); top = Math.min(top, el.getBoundingClientRect().top); }
          const er = el.getBoundingClientRect();
          const hit = ctl.filter((r) => r.bottom > top && r.left < er.right && r.right > er.left).map((r) => r.bottom);
          return { top, rowTop: rowEl.getBoundingClientRect().top, ctlBottom: Math.max(...ctl.map((r) => r.bottom)), hit };`);
        await sleep(30); move(it.x + it.w / 2, it.y + it.h / 2);
        const r = await peak;
        await shot("headroom" + sfx);
        g.peakRise = it.y - r.top; g.clear = r.top - r.ctlBottom;
        console.log(`        peak top ${r.top.toFixed(1)} (risen ${g.peakRise.toFixed(1)} px), header controls end ${r.ctlBottom.toFixed(1)} (${g.clear.toFixed(1)} px clear), row top ${r.rowTop.toFixed(1)}`);
        if (g.clear < CLEAR) v.push(`at its peak the item (top ${r.top.toFixed(1)}) comes within ${g.clear.toFixed(1)} px of the header's controls (bottom ${r.ctlBottom.toFixed(1)}; expected ≥ ${CLEAR})`);
        if (r.hit.length) v.push(`at its peak the item (top ${r.top.toFixed(1)}) runs into a header control above it (bottom ${r.hit.map((x) => x.toFixed(1))})`);
        if (r.top < r.rowTop + 1) v.push(`at its peak the item is clipped by the row's top (${r.top.toFixed(1)} vs ${r.rowTop.toFixed(1)})`);
        return v;
      });

      await cell("bar:leave" + sfx, async () => {
        const v = [];
        let s = await state();
        const a = s.items[0];
        move(a.x + a.w / 2, a.y + a.h / 2); await sleep(350);
        move(a.x + a.w / 2, a.y - 25); await sleep(700); // up into the head's empty space (the row reaches under it): not on the items
        s = await state();
        if (s.items.some((i) => i.mag > 1.002)) v.push(`the pointer over the bar's header (above the items) still magnifies them (${s.items.map((i) => i.mag)})`);
        move(a.x + a.w / 2, a.y - 80); await sleep(700); // up, off the bar
        s = await state();
        const lifted = s.items.filter((i) => i.lift < -0.1 || i.mag > 1.002).length;
        if (lifted) v.push(`${lifted} item(s) still lifted after the pointer left the row`);
        if (s.glow) v.push("a hover glow stayed after the pointer left the row");
        return v;
      });

      // what a pointer sweep costs the renderer, read from Chromium's own trace (no rAF meter of ours): the dock's frame reads
      // cached geometry and the hovered item's glow reads the item's box once per dock frame, after the dock's writes — so no
      // script forces a layout, and the style recalc it does force (the glow's read) restyles only the moved items (--dock
      // doesn't inherit). The dock frame's live scrollLeft read adds one while a CSS transition runs (a hover change's glow
      // fade): style is dirty from the frame's animation update by then. A hover change re-renders only the items it moves
      // between (the hovered item lives outside PlaylistBar's state), counted through a React DevTools hook. Runs last: it
      // reloads the page with the hook installed (the next shape loads it again).
      await cell("bar:sweepCost" + sfx, async () => {
        const v = [];
        const d = win.webContents.debugger; if (!d.isAttached()) d.attach("1.3");
        // components that rendered per commit: a fiber not in the previous commit's tree (React cloned it) with PerformedWork
        // (flag 1) set — a cloned fiber that bailed out has it cleared
        await d.sendCommand("Page.enable");
        const { identifier } = await d.sendCommand("Page.addScriptToEvaluateOnNewDocument", { source: `(() => {
          const S = window.__rc = { on: false, commits: 0, renders: 0 }; let seen = new WeakSet();
          window.__REACT_DEVTOOLS_GLOBAL_HOOK__ = { supportsFiber: true, renderers: new Map(), inject: () => 1, checkDCE() {},
            onScheduleFiberRoot() {}, onCommitFiberUnmount() {}, onPostCommitFiberRoot() {},
            onCommitFiberRoot(id, root) { const next = new WeakSet(); let n = 0; const st = [root.current];
              while (st.length) { const x = st.pop(); next.add(x); if (!seen.has(x) && (x.flags & 1) && [0, 1, 11, 14, 15].includes(x.tag)) n++;
                if (x.child) st.push(x.child); if (x.sibling) st.push(x.sibling); }
              seen = next; if (S.on) { S.commits++; S.renders += n; } } };
        })();` });
        await win.loadURL(withToken(U + "/"));
        await d.sendCommand("Page.removeScriptToEvaluateOnNewDocument", { identifier });
        for (let i = 0; i < 100; i++) { if (await js(`document.querySelectorAll('.pl-item').length`) >= 3) break; await sleep(100); }
        if (!(await js(`!!window.__rc`))) return ["the React DevTools hook wasn't installed before the page loaded"];
        win.setContentSize(1000, 800); move(5, 5); await sleep(1200);
        await page(`${row}.scrollLeft = 0;`); await sleep(300);
        const s = await state();
        const W = await js("innerWidth");
        const its = s.items.filter((i) => i.x + i.w < W);
        if (its.length < 3) return ["fewer than 3 items on screen"];
        const y = its[0].y + its[0].h / 2, x0 = its[0].x + 4, x1 = its[its.length - 1].x + its[its.length - 1].w - 4;
        const evs = []; let done;
        const onMsg = (_e, method, params) => { if (method === "Tracing.dataCollected") evs.push(...params.value); else if (method === "Tracing.tracingComplete") done(); };
        d.on("message", onMsg);
        await d.sendCommand("Performance.enable");
        const metrics = async () => Object.fromEntries((await d.sendCommand("Performance.getMetrics")).metrics.map((m) => [m.name, m.value]));
        await page(`window.__rc.on = true; window.__hov = 0;
          window.__mo = new MutationObserver((ms) => { for (const m of ms) if (m.target.classList?.contains("hov") !== m.oldValue?.split(" ").includes("hov")) window.__hov++; });
          window.__mo.observe(${row}, { subtree: true, attributeFilter: ["class"], attributeOldValue: true });`);
        await d.sendCommand("Tracing.start", { categories: "devtools.timeline", transferMode: "ReportEvents" });
        const m0 = await metrics();
        // the bar:sweep sweep (~60 moves/s, there and back), then a slow one (~4 moves per item pitch per frame-ish)
        for (let k = 0; k < 2; k++) for (let i = 0; i <= 60; i++) { const t = k ? 1 - i / 60 : i / 60; move(x0 + (x1 - x0) * t, y); await sleep(16); }
        for (let i = 0; i <= 150; i++) { move(x0 + (x1 - x0) * (i / 150), y); await sleep(16); }
        await sleep(600);
        const m1 = await metrics();
        const complete = new Promise((r) => { done = r; });
        await d.sendCommand("Tracing.end"); await complete;
        d.removeListener("message", onMsg);
        const rc = await page(`window.__rc.on = false; window.__mo.disconnect(); return { ...window.__rc, hov: window.__hov };`);
        // the renderer's main thread: the one that fired the dock's frames
        const by = new Map();
        for (const e of evs) if (e.name === "EventDispatch" && e.args?.data?.type === "dockframe") { const k = `${e.pid}:${e.tid}`; by.set(k, (by.get(k) || 0) + 1); }
        const main = [...by.entries()].sort((a, b) => b[1] - a[1])[0]?.[0];
        if (!main) return ["no dock frame in the trace — the sweep proved nothing"];
        const xs = evs.filter((e) => `${e.pid}:${e.tid}` === main && e.ph === "X").sort((a, b) => a.ts - b.ts || (b.dur || 0) - (a.dur || 0));
        const SCRIPT = new Set(["FunctionCall", "EventDispatch", "FireAnimationFrame", "TimerFire", "FireIdleCallback", "EvaluateScript", "v8.callFunction"]);
        const whoS = {}; const stack = []; let frames = 0, fStyle = 0, fLayout = 0, styleN = 0, styleEls = 0, layoutN = 0, ioN = 0;
        for (const e of xs) {
          while (stack.length && stack[stack.length - 1].ts + (stack[stack.length - 1].dur || 0) <= e.ts) stack.pop();
          const forced = stack.some((p) => SCRIPT.has(p.name));
          if (e.name === "EventDispatch" && e.args?.data?.type === "dockframe") frames++;
          else if (e.name === "UpdateLayoutTree") { styleN++; styleEls += e.args?.elementCount || 0; if (forced) fStyle++;
            if (forced) { const p = [...stack].reverse().find((q) => SCRIPT.has(q.name)); const k = `${p.name}:${p.args?.data?.type || p.args?.data?.functionName || ""}@${p.args?.data?.lineNumber ?? ""}:${p.args?.data?.columnNumber ?? ""}`; whoS[k] = (whoS[k] || 0) + 1; } }
          else if (e.name === "Layout") { layoutN++; if (forced) fLayout++; }
          else if (e.name === "IntersectionObserverController::computeIntersections") ioN++;
          stack.push(e);
        }
        const per = (n) => (n / frames).toFixed(2);
        console.log(`        ${frames} dock frames: style recalcs ${styleN} (${fStyle} forced by script, ${per(fStyle)}/frame; ${per(styleEls)} elements/frame), layouts ${layoutN} (${fLayout} forced, ${per(fLayout)}/frame);`
          + ` metrics: RecalcStyleCount +${m1.RecalcStyleCount - m0.RecalcStyleCount}, LayoutCount +${m1.LayoutCount - m0.LayoutCount},`
          + ` IntersectionObserver passes ${ioN}, script ${Math.round((m1.ScriptDuration - m0.ScriptDuration) * 1000)} ms, task ${Math.round((m1.TaskDuration - m0.TaskDuration) * 1000)} ms`);
        console.log(`        forced recalcs by (script@line:col): ${JSON.stringify(whoS)}`);
        console.log(`        React: ${rc.commits} commits, ${rc.renders} component renders for ${rc.hov} .hov class toggles (${rc.hov ? (rc.renders / rc.hov).toFixed(1) : "-"} per toggle)`);
        if (frames < 40) v.push(`only ${frames} dock frames during the sweep — it proved nothing`);
        if (rc.hov < 2 * (its.length - 1)) v.push(`only ${rc.hov} hover changes across ${its.length} items — the sweep proved nothing`);
        if (fLayout > frames * 0.1) v.push(`script forced ${fLayout} layouts in ${frames} dock frames (expected ~0: the dock's geometry is cached and the glow reads after the dock writes)`);
        if (fStyle > frames * 1.7) v.push(`script forced ${fStyle} style recalcs in ${frames} dock frames (expected ~1 per frame — the glow's read after the dock's writes — plus one while a transition runs)`);
        if (styleEls > frames * 15) v.push(`${per(styleEls)} elements restyled per dock frame (expected only the moved items and the glow: --dock must not inherit)`);
        if (rc.hov && rc.renders / rc.hov > 6) v.push(`${(rc.renders / rc.hov).toFixed(1)} component renders per .hov toggle (expected only the items the hover moves between)`);
        return v;
      });
    }

    await cell("bar:shapes", async () => {
      const a = seen["1:1"], b = seen["16:9"];
      if (!a || !b) return ["a shape wasn't measured — proved nothing"];
      const v = [], off = (p, q) => Math.abs(p - q) / Math.max(Math.abs(p), Math.abs(q));
      console.log(`        bar ${a.barH.toFixed(1)} / ${b.barH.toFixed(1)} px tall; a neighbour moves ${a.push} / ${b.push} px sideways, lifts ${a.nLift} / ${b.nLift} px (Square / Widescreen)`);
      if (Math.abs(a.barH - b.barH) > 0.5) v.push(`the bar is ${a.barH.toFixed(1)} px tall at Square, ${b.barH.toFixed(1)} px at Widescreen (expected equal)`);
      if (!(a.push > 1 && b.push > 1 && a.nLift > 0.5 && b.nLift > 0.5)) return [...v, `the neighbour barely moved (${a.push} / ${b.push} px, lift ${a.nLift} / ${b.nLift}) — proved nothing`];
      if (off(a.push, b.push) > 0.15) v.push(`a neighbour moves ${a.push} px sideways at Square, ${b.push} px at Widescreen (expected within 15 %)`);
      if (off(a.nLift, b.nLift) > 0.15) v.push(`a neighbour lifts ${a.nLift} px at Square, ${b.nLift} px at Widescreen (expected within 15 %)`);
      return v;
    });

    // the Play button's cells: every playlist setting is sent (POST /playlist/state merges field by field), then a fresh page
    const PS = (o = {}) => ({ order: 0, overrideGlobalSettings: true, intervalSeconds: 600, switchWhenVideoEnds: false, maxPlaySeconds: 0,
      separateSceneTiming: true, switchScenesAfterSeconds: 1800, playlistStart: "start_over",
      transitionEnabled: true, transitionEffectIds: ["fade"], transitionDurationMs: 300, transitionDurationMaxMs: 0, transitionShuffle: false, ...o });
    const open = async (o) => {
      await post("/playlist/state", { videoPaths: K, settings: PS(o), name: null });
      win.setContentSize(1000, 800);
      await win.loadURL(withToken(U + "/"));
      for (let i = 0; i < 100; i++) { if (await js(`document.querySelectorAll('.pl-item').length`) >= K.length) break; await sleep(100); }
      await sleep(600);
    };
    // the page reads settings when it loads (a POST /settings from outside sends it no settings-changed)
    const reload = async () => {
      await win.loadURL(withToken(U + "/"));
      for (let i = 0; i < 100; i++) { if (await js(`document.querySelectorAll('.pl-item').length`) >= K.length) break; await sleep(100); }
      await sleep(600);
    };
    const plays = async () => (await http("GET", "/current")).json?.path ?? null;
    const until = async (f, ms) => { const t0 = Date.now(); while (Date.now() - t0 < ms) { if (await f()) return Date.now() - t0; await sleep(40); } return null; };
    // holds Play's request back for `ms`; with a `reply` it is never sent and answers that
    const hold = (ms, reply = null) => page(`const f = window.__plF = window.__plF || window.fetch;
      window.fetch = async (u, o) => { if (!String(u).split("?")[0].endsWith("/playlist/play")) return f(u, o);
        await new Promise((r) => setTimeout(r, ${ms}));
        return ${reply ? `new Response(${JSON.stringify(JSON.stringify(reply))}, { headers: { "Content-Type": "application/json" } })` : "f(u, o)"}; };`);
    const look = () => page(`const b = document.querySelector(".play-btn"), f = [...b.querySelectorAll(".xfade > *")].find((e) => !e.hasAttribute("data-off")), c = getComputedStyle(b), root = document.documentElement.classList;
      return { text: (f ?? b).textContent.trim(), busy: b.getAttribute("aria-busy") === "true", spin: !!b.querySelector(".side-sub-spin")?.getAnimations().some((a) => a.playState === "running"),
        glow: c.boxShadow, bg: c.backgroundColor, live: root.contains("bg-live"), noGlow: root.contains("no-glow"), noMotion: root.contains("no-motion") };`);
    const ended = (ms) => until(async () => !(await look()).busy, ms);
    const SELS = { play: ".play-btn .xfade > :first-child", starting: ".play-btn .xfade > :last-child" };
    // press (a click event), then per frame: [ms, busy, the button's layout width and place, its neighbour's place], and the faces;
    // `base` is that layout before the click, so a resize on the very first render after it is seen too
    const press = (ms) => page(`const b = document.querySelector(".play-btn"), n = b.previousElementSibling, frames = [], p = ${SAMPLE(SELS, 900)};
      await new Promise((r) => requestAnimationFrame(r)); await new Promise((r) => requestAnimationFrame(r));
      const base = [b.offsetWidth, b.offsetLeft, n.offsetLeft]; const t0 = performance.now(); b.click();
      await new Promise((res) => { const f = () => { const t = performance.now() - t0; frames.push([Math.round(t), b.getAttribute("aria-busy") === "true", b.offsetWidth, b.offsetLeft, n.offsetLeft]);
        if (t < ${ms}) requestAnimationFrame(f); else res(); }; requestAnimationFrame(f); });
      return { base, frames, faces: await p };`);

    await cell("bar:playPress", async () => {
      const v = [];
      try {
        await open();
        await post("/playlist/play-from", { paths: K, startIndex: 1, settings: PS() });
        if (await until(async () => (await plays()) === K[1], 8000) === null) return ["the second item never played — proved nothing"];
        await sleep(700);
        const rest = await look();
        if (rest.text !== "Play" || rest.busy) v.push(`at rest the button reads ${JSON.stringify(rest)}`);
        await hold(1500);
        const r = await press(700);
        const at = r.frames.findIndex((f) => f[1]);
        console.log(`        starting after ${at < 0 ? "-" : r.frames[at][0]} ms; Play ${brief(r.faces.play)}; Starting ${brief(r.faces.starting)}`);
        if (at < 0) return [...v, "a press shows nothing on the button while its request is out"];
        if (at > 2) v.push(`the press shows on the button only ${at} frames (${r.frames[at][0]} ms) after it`);
        for (const [i, what] of [[2, "the button's width"], [3, "the button's place"], [4, "its neighbour's place"]])
          { const seen = new Set([r.base[i - 2], ...r.frames.map((f) => f[i])]); if (seen.size > 1) v.push(`${what} changed while it started: ${[...seen]}`); }
        v.push(...judge("Play", r.faces.play, { leave: true, still: false }), ...judge("Starting", r.faces.starting, { appear: true, still: false, maxMs: 400 }));
        const st = await look();
        await shot("play-starting");
        if (st.text !== "Starting" || !st.busy || !st.spin) v.push(`while its request is out the button reads ${JSON.stringify(st)}`);
        if (st.glow === "none") v.push("starting, the button has no glow");
        if ((await plays()) !== K[1]) v.push("the request went out before it was let go — proved nothing");
        if (await ended(6000) === null) v.push("the wallpaper started and the button still says Starting");
        if ((await plays()) !== K[0]) v.push(`Play's state ended with ${await plays()} playing, not the first item`);
        await sleep(600);
        const back = await look();
        await shot("play-back");
        if (back.text !== "Play") v.push(`up, the button reads ${JSON.stringify(back)}`);

        // refused: the reason is said and the state ends, not before the faces' roll does
        await hold(0, { message: "Too quick" });
        const q = await press(250);
        if (!q.frames.at(-1)[1]) v.push("a Play answered at once flickers its state (gone within 250 ms)");
        if (await ended(2000) === null) v.push("a refused Play stays Starting");
        if (!(await page(`return document.body.textContent.includes("Too quick");`))) v.push("a refused Play doesn't say why");
        await sleep(500);

        // Glow effects off: no glow of its own; with a live wallpaper behind the page it keeps its fill
        await setSettings({ glows: false, liveWallpaperBehindAllTabs: true });
        await reload();
        if (await until(async () => { const l = await look(); return l.noGlow && l.live; }, 3000) === null) v.push("no-glow / bg-live never went on — proved nothing");
        await hold(2000, { message: "x" }); // answered after press()'s 900 ms face sample, so look() reads it still starting
        await press(500);
        const ng = await look();
        await shot("play-noglow-bglive");
        if (!ng.busy) v.push("no-glow / bg-live: no starting state — proved nothing");
        if (ng.glow !== "none" && !/^rgba\(0, 0, 0, 0\)/.test(ng.glow)) v.push(`no-glow: the starting button glows (${ng.glow})`);
        if (ng.bg !== st.bg) v.push(`bg-live: the button's fill is ${ng.bg}, ${st.bg} without`);
        await ended(4000);

        // Smooth window animations off: the faces only cross-fade, in place; the spinner still turns
        await setSettings({ glows: true, liveWallpaperBehindAllTabs: false, morphs: false });
        await reload();
        if (await until(async () => (await look()).noMotion, 3000) === null) v.push("no-motion never went on — proved nothing");
        await sleep(500);
        await hold(1500, { message: "x" });
        const m = await press(700);
        const mo = await look();
        await shot("play-motionoff");
        console.log(`        motion off: Play ${brief(m.faces.play)}; Starting ${brief(m.faces.starting)}`);
        v.push(...judge("motion off: Play", m.faces.play, { leave: true }), ...judge("motion off: Starting", m.faces.starting, { appear: true }));
        if (!mo.spin) v.push("motion off: the spinner stands still");
        return v;
      } finally {
        await setSettings({ glows: true, liveWallpaperBehindAllTabs: false, morphs: true });
        await page(`if (window.__plF) window.fetch = window.__plF;`); await post("/stop");
      }
    });

    await cell("bar:playResume", async () => {
      const v = [];
      try {
        await open({ playlistStart: "resume" });
        await post("/playlist/play-from", { paths: K, startIndex: 2, settings: PS({ playlistStart: "resume" }) });
        if (await until(async () => (await plays()) === K[2], 8000) === null) return ["the third item never played — proved nothing"];
        await sleep(1000);
        await page(`document.querySelector(".play-btn").click();`);
        if (await until(async () => (await look()).busy, 400) === null) return ["a press shows nothing on the button"];
        const ms = await ended(5000), now = await plays();
        console.log(`        a resume Play's state ended after ${ms} ms`);
        if (ms === null) v.push("a Play that resumes what plays leaves the button Starting");
        if (now !== K[2]) v.push(`the Play switched to ${now} — proved nothing`);
        return v;
      } finally { await post("/stop"); }
    });

    // A Play while the player isn't running (gone a few seconds: the backend's event connection is in its reconnect
    // backoff): the backend starts it again (with what it showed: --restore) and listens before it switches, so the bar
    // learns the playlist's item when it plays; "Starting" holds until then, never ending on the restarted player's
    // word about the wallpaper it brought back.
    await cell("bar:playCold", async () => {
      const v = [];
      try {
        await open();
        await post("/apply", { path: K[2] });
        if (await until(async () => (await plays()) === K[2], 8000) === null) return ["the third item never played — proved nothing"];
        await sleep(800);
        cp.spawnSync(E.LIASCAPE_PLAYER_BIN, ["ctl", "--timeout-ms", "3000", "quit"], { env: { ...E }, timeout: 8000 });
        await sleep(3000);
        if (cp.spawnSync(E.LIASCAPE_PLAYER_BIN, ["ctl", "--timeout-ms", "500", "hello"], { env: { ...E }, timeout: 4000 }).status === 0)
          return ["the player still answers after quit — proved nothing"];
        // per frame from the press: [ms, Starting on, the ringed item's index]
        const f = await page(`const b = document.querySelector(".play-btn"), frames = [], t0 = performance.now(); b.click();
          const at = () => [...document.querySelectorAll(".pl-item")].findIndex((e) => e.classList.contains("playing"));
          await new Promise((res) => { const s = () => { const t = performance.now() - t0; frames.push([Math.round(t), b.getAttribute("aria-busy") === "true", at()]);
            if (t < 8000 && !(frames.at(-1)[2] === 0 && !frames.at(-1)[1])) requestAnimationFrame(s); else res(); }; requestAnimationFrame(s); });
          return frames;`);
        const ring = f.find((x) => x[2] === 0), off = f.find((x, i) => i > 0 && !x[1] && f[i - 1][1]);
        console.log(`        the ring on the first item after ${ring?.[0] ?? "-"} ms; Starting ended after ${off?.[0] ?? "-"} ms`);
        if (!f.some((x) => x[1])) return [...v, "the press showed no Starting — proved nothing"];
        if (!ring) {
          const now = await plays(), seen = [...new Set(f.map((x) => x[2]))];
          if (now !== K[0]) return [...v, `the first item never played after a cold Play (${now} plays) — proved nothing`];
          return [...v, `the first item plays, but the bar never showed it in ${f.at(-1)[0]} ms (rings seen: ${seen})`];
        }
        if (!off) v.push("the first item plays and the button still says Starting");
        else if (off[0] < ring[0]) v.push(`"Starting" ended ${ring[0] - off[0]} ms before the first item played (the ring still on item ${off[2]})`);
        return v;
      } finally { await post("/stop"); }
    });
    // Load Playlist's rows: rename in place and delete (components/LoadPlaylistModal.tsx)
    const key = (k) => { for (const type of ["keyDown", "keyUp"]) win.webContents.sendInputEvent({ type, keyCode: k }); };
    const named = () => page(`return [...document.querySelectorAll(".pl-row:not([data-leaving])")].map((e) => e.dataset.name);`);
    const rowOf = (n) => `.pl-row[data-name="${n}"]`;
    const clickOn = async (sel) => { const r = await page(`const r = document.querySelector(${JSON.stringify(sel)})?.getBoundingClientRect(); return r ? [r.x + r.width / 2, r.y + r.height / 2] : null;`);
      if (!r) throw new Error(`not found: ${sel}`);
      move(r[0], r[1]); for (const type of ["mouseDown", "mouseUp"]) win.webContents.sendInputEvent({ type, x: Math.round(r[0]), y: Math.round(r[1]), button: "left", clickCount: 1 }); };
    const during = async (sels, act, ms = 900, shotAs = null) => { const p = page(`return await ${SAMPLE(sels, ms)}`); await sleep(120); await act(); if (shotAs) { await sleep(90); await shot(shotAs); } return p; };
    // a glide: in-between places on the way from the first to the last; `jump`: none (motion off)
    const travel = (what, fr, motion) => { const ys = fr.filter((f) => f[1] != null).map((f) => f[3]), a = ys[0], b = ys.at(-1);
      if (ys.length < 5 || Math.abs(a - b) < 10) return [`${what} never moved (${a} → ${b}) — proved nothing`];
      const mid = new Set(ys.filter((y) => y > Math.min(a, b) + 1 && y < Math.max(a, b) - 1)).size;
      return motion ? (mid >= 3 ? [] : [`${what} jumped ${a} → ${b} (${mid} in-between places)`]) : mid ? [`motion off: ${what} glided (${mid} in-between places)`] : []; };
    const openLoad = async (motion, names, more = {}) => {
      for (const n of (await http("GET", "/playlist/names")).json ?? []) await post("/playlist/delete", { name: n });
      for (const n of names) await post("/playlist/save", { name: n, playlist: { videoPaths: K.slice(0, 2), settings: PS(), name: n } });
      await setSettings({ morphs: motion, glows: true, liveWallpaperBehindAllTabs: false, ...more });
      await reload();
      for (let i = 0; i < 50 && (await js(`document.documentElement.classList.contains("no-motion")`)) === motion; i++) await sleep(100);
      await page(`document.querySelector('.playlist-bar-head [title="Load playlist"]').click();`); await sleep(900);
      const got = await named(); if (got.join() !== names.join()) throw new Error(`the dialog lists ${got}, want ${names}`);
    };
    // what's wrong with the rows' buttons of these labels ("Rename", "Delete": "<label> <name>"; else the label itself): each
    // one shown (its opacity up the tree), whole inside its own row, right of the name and of the one before it, and what a
    // pointer at its middle hits (a click at the box of a hidden or covered button would pass without it)
    const buttonsShown = (rows, labels) => page(`const v = [];
      for (const n of ${JSON.stringify(rows)}) { const row = document.querySelector('.pl-row[data-name="' + n + '"]'); if (!row) { v.push("no row " + n); continue; }
        const R = row.getBoundingClientRect(); let from = row.querySelector(".pl-name").getBoundingClientRect().right;
        for (const l of ${JSON.stringify(labels)}) { const what = n + "'s " + l + " button";
          const b = row.querySelector('[aria-label="' + (/^(Rename|Delete)$/.test(l) ? l + " " + n : l) + '"]'); if (!b) { v.push("no " + what); continue; }
          let op = 1; for (let x = b; x; x = x.parentElement) op *= +getComputedStyle(x).opacity;
          const r = b.getBoundingClientRect(), hit = document.elementFromPoint(r.x + r.width / 2, r.y + r.height / 2), at = [r.x, r.y, r.right, r.bottom].map(Math.round).join();
          if (op < 0.95 || getComputedStyle(b).visibility !== "visible") v.push(what + " can't be seen (opacity " + op + ")");
          if (!r.width || r.top < R.top - 0.5 || r.bottom > R.bottom + 0.5 || r.left < from - 0.5 || r.right > R.right + 0.5) v.push(what + " isn't in its place in the row (" + at + ", the row " + [R.x, R.y, R.right, R.bottom].map(Math.round).join() + ")");
          if (!b.contains(hit)) v.push("a pointer on " + what + " hits " + (hit?.className?.baseVal ?? hit?.className ?? hit));
          from = r.right; } }
      return v;`);
    // in-page source: under(el) = what a pointer at the middle of `el` hits ("itself", else that element's name)
    const HIT = `const hitAt = (x, y) => document.elementFromPoint(x, y), nameOf = (e) => (e ? e.tagName.toLowerCase() + "." + (e.className?.baseVal ?? e.className) : "nothing");
      const under = (el) => { if (!el) return "not there"; const r = el.getBoundingClientRect(), e = hitAt(r.x + r.width / 2, r.y + r.height / 2); return el.contains(e) ? "itself" : nameOf(e); };`;
    const UNDO = '.topbar [aria-label="Undo"]';
    const size = () => page(`const r = document.querySelector(".pl-modal").getBoundingClientRect(); return [r.x, r.y, r.width, r.height].map((x) => +x.toFixed(1)).join();`);
    // refused once the dialog is closed and another tab is open: said there, under the screen carousel (store sayRefused)
    await cell("dialog:elsewhere", async () => {
      const v = [];
      try {
        await openLoad(true, ["Autumn", "Night"]);
        await page(`const f = window.fetch.bind(window); window.__asked = false;
          window.fetch = async (u, o) => { if (!String(u).split("?")[0].endsWith("/playlist/rename")) return f(u, o);
            window.__asked = true; await new Promise((go) => { window.__answer = go; }); return f(u, o); };`);
        await clickOn('.pl-modal [aria-label="Rename Autumn"]'); await sleep(400);
        await win.webContents.insertText("Night"); await sleep(100); key("Enter");
        if (await until(() => js("window.__asked"), 3000) === null) return ["the rename was never sent — proved nothing"];
        await js(`[...document.querySelectorAll(".pl-modal button")].find((b) => b.textContent === "Cancel").click()`); await sleep(700);
        await js(`[...document.querySelectorAll(".topbar .tab")].find((b) => b.textContent.trim() === "Settings").click()`); await sleep(600);
        await js("window.__answer()");
        const said = () => js(`document.querySelector('.topbar > [data-notice="screens"]')?.textContent ?? null`);
        if (await until(said, 3000) === null) v.push("nothing on Settings says the rename was refused");
        else if (!/Another playlist is called "Night"/.test(await said())) v.push(`Settings says ${JSON.stringify(await said())}`);
        return v;
      } finally { await reload(); }
    });
    const lineSays = () => js(`document.querySelector(".playlist-bar-head .status .st-layer:not(.out)")?.textContent ?? ""`);
    const inDialog = (label) => js(`[...document.querySelectorAll(".pl-modal button")].find((b) => b.textContent.trim() === ${JSON.stringify(label)}).click()`);
    await cell("dialog:saveFails", async () => {
      try {
        await openLoad(true, ["Autumn"]); await inDialog("Cancel"); await sleep(600);
        await page(`const f = window.fetch.bind(window); window.__asked = false;
          window.fetch = (u, o) => { if (!String(u).split("?")[0].endsWith("/playlist/save")) return f(u, o); window.__asked = true; return Promise.resolve(new Response("", { status: 500 })); };
          document.querySelector('.playlist-bar-head [title="Save playlist"]').click();`); await sleep(500);
        await win.webContents.insertText("Winter"); await sleep(100); key("Enter");
        if (await until(() => js("window.__asked"), 3000) === null) return ["the save was never sent: proved nothing"];
        return await until(async () => /Couldn't save the playlist "Winter"/.test(await lineSays()), 3000) === null ? [`the save failed and the line says ${JSON.stringify(await lineSays())}`] : [];
      } finally { await reload(); }
    });
    await cell("dialog:loadGone", async () => {
      const v = [], bar = () => page(`return [...document.querySelectorAll(".pl-item:not([data-leaving])")].map((e) => e.dataset.key).join();`);
      try {
        await openLoad(true, ["Autumn", "Night"]);
        const was = await bar();
        await post("/playlist/delete", { name: "Night" });
        await clickOn(`${rowOf("Night")} .pl-name`); await sleep(200); await inDialog("Load");
        if (await until(async () => /The playlist "Night" isn't saved any more/.test(await lineSays()), 3000) === null) v.push(`the line says ${JSON.stringify(await lineSays())}`);
        if ((await bar()) !== was) v.push(`the bar changed: ${was} to ${await bar()}`);
        await page(`document.querySelector('.playlist-bar-head [title="Load playlist"]').click();`); await sleep(900);
        if ((await named()).join() !== "Autumn") v.push(`the dialog still lists ${await named()}`);
        return v;
      } finally { await reload(); }
    });
    const dialogs = () => js(`document.querySelectorAll(".modal-backdrop:not([data-closing])").length`);
    const left = async (n) => (await until(async () => (await dialogs()) === n, 1500)) !== null;
    await cell("dialog:escape", async () => {
      const v = [];
      try {
        await open();
        await page(`const b = document.querySelector('.playlist-bar-head [title="Playlist settings"]'); b.focus(); b.click();`); await sleep(700);
        await page(`document.querySelector(".tr-open").click();`); await sleep(700);
        if ((await dialogs()) !== 2) return [`${await dialogs()} dialogs open, want Playlist settings and its transitions — proved nothing`];
        key("Escape");
        if (!(await left(1))) return [`Escape on the transitions: ${await dialogs()} dialogs open, want 1`];
        if (await js(`document.querySelector(".tr-modal")?.closest(".modal-backdrop").matches(":not([data-closing])") ?? false`)) v.push("Escape closed the settings under the transitions");
        await sleep(900); key("Escape");
        if (!(await left(0))) v.push("Escape doesn't close Playlist settings");
        await openLoad(true, ["Autumn"]);
        await clickOn('.pl-modal [aria-label="Rename Autumn"]'); await sleep(400); key("Escape"); await sleep(600);
        if ((await dialogs()) !== 1 || await js(`!!document.querySelector(".pl-rename")`)) v.push("Escape in a name being edited doesn't leave the edit alone");
        key("Escape");
        if (!(await left(0))) v.push("Escape doesn't close Load Playlist");
        return v;
      } finally { await reload(); }
    });
    await cell("dialog:noEffects", async () => {
      const v = [], J = JSON.stringify;
      try {
        const fx = (await http("GET", "/transitions")).json, chosen = [fx.find((e) => !e.defaultOn) ?? fx[0], fx.findLast((e) => e.defaultOn)].map((e) => e.id);
        const names = J(fx.filter((e) => chosen.includes(e.id)).map((e) => e.name).sort());
        const saved = async () => J((await http("GET", "/playlist/state")).json.settings.transitionEffectIds);
        await open({ transitionEffectIds: chosen }); // the page's list of effects is kept once read: a fresh page
        if ((await saved()) !== J(chosen)) return [`the chosen effects are ${await saved()}, want ${J(chosen)} — proved nothing`];
        await page(`const f = window.fetch; window.fetch = (u, o) => { if (new URL(String(u), location.href).pathname !== "/transitions") return f(u, o); window.fetch = f; return Promise.reject(new TypeError("Failed to fetch")); };
          document.querySelector('.playlist-bar-head [title="Playlist settings"]').click();`); await sleep(600);
        await page(`document.querySelector(".tr-open").click();`); await sleep(700);
        const picker = () => page(`const m = document.querySelector(".tr-modal"), b = (t) => [...m.querySelectorAll(".tr-row .btn")].find((e) => e.textContent.trim() === t);
          return { says: m.querySelector(".tr-empty")?.textContent ?? null, rest: ["Toggle all", "Default"].map((t) => b(t).disabled), on: [...m.querySelectorAll(".tr-chip.on")].map((e) => e.textContent.trim()).sort(), count: m.querySelector(".tr-count").textContent };`);
        const a = await picker();
        if (a.says !== "Couldn't load the effects. Retry") v.push(`it says ${JSON.stringify(a.says)}`);
        if (a.rest.join() !== "true,true") v.push(`with no effects read, Toggle all and Default can be pressed (at rest: ${a.rest})`);
        await page(`[...document.querySelectorAll(".tr-modal .tr-row .btn")].find((e) => e.textContent.trim() === "Default").click();`); await sleep(400);
        if ((await picker()).count !== "2 selected" || (await saved()) !== J(chosen)) v.push(`Default pressed without the list: ${(await picker()).count}, saved ${await saved()}, want ${J(chosen)}`);
        if (!(await page(`const r = document.querySelector(".tr-empty button"); r?.click(); return !!r;`))) return [...v, "no Retry"];
        if (await until(async () => J((await picker()).on) === names, 3000) === null) v.push(`after Retry: ${J(await picker())}, want ${names} on`);
        if ((await saved()) !== J(chosen)) v.push(`after Retry the saved effects are ${await saved()}, want ${J(chosen)}`);
        if ((await picker()).rest.join() !== "false,false") v.push("after Retry the two buttons still rest");
        return v;
      } finally { await reload(); }
    });
    for (const mode of ["on", "off"]) {
      const motion = mode === "on", NAMES = ["Autumn", "Night", "Ocean", "Winter"];
      await cell(`dialog:rename:${mode}`, async () => {
        const v = [];
        try {
          await openLoad(motion, NAMES);
          const box0 = await size();
          const f = await during({ field: ".pl-rename", acts: `${rowOf("Autumn")} [aria-label="Save the name"]` }, () => clickOn('.pl-modal [aria-label="Rename Autumn"]'));
          v.push(...judge("the name's field", f.field, { appear: true }), ...judge("its save button", f.acts, { appear: true }));
          const at = await page(`const a = document.activeElement; return [a?.matches(".pl-rename input") ? a.value.slice(a.selectionStart, a.selectionEnd) : null,
            document.querySelector(".pl-rename").getBoundingClientRect().x - document.querySelector(".pl-row .pl-name").getBoundingClientRect().x];`);
          v.push(...await buttonsShown(["Autumn"], ["Save the name", "Keep the old name"]));
          if (at[0] !== "Autumn") v.push(`the field isn't focused with its name selected (${JSON.stringify(at[0])})`);
          if (Math.abs(at[1]) > 0.6) v.push(`the field isn't where the name was (${at[1]} px off)`);
          await win.webContents.insertText("Night"); await sleep(100);
          const no = await during({ note: ".pl-note" }, () => key("Enter"));
          v.push(...judge("why it was refused", no.note, { appear: true }));
          await shot(`dialog-refused-${mode}`);
          const note = await page(`return [document.querySelector(".pl-note")?.textContent, document.querySelector(".pl-rename input")?.value, document.querySelector(".pl-note")?.scrollWidth <= document.querySelector(".pl-note")?.clientWidth];`);
          if (note[0] !== "Another playlist has that name." || note[1] !== "Night" || !note[2]) v.push(`a taken name: ${JSON.stringify(note)}`);
          if ((await named()).join() !== NAMES.join()) v.push(`a refused rename changed the list: ${await named()}`);
          key("Escape"); await sleep(400);
          if (await js(`!!document.querySelector(".pl-rename, .pl-note")`)) v.push("Escape left the edit open");
          if (!(await js(`!!document.querySelector(".pl-modal")`))) v.push("Escape closed the dialog with the edit");
          await clickOn(`${rowOf("Autumn")} .pl-name`); await sleep(200); // picked: it stays picked under its new name
          await clickOn('.pl-modal [aria-label="Rename Autumn"]'); await sleep(400);
          await win.webContents.insertText("Zen"); await sleep(100);
          const g = await during({ row: '.pl-row[data-key="Autumn"]', night: rowOf("Night") }, () => key("Enter"), 1100, `dialog-rename-mid-${mode}`);
          v.push(...travel("the renamed row", g.row, motion), ...travel("the row under it", g.night, motion));
          if ((await named()).join() !== "Night,Ocean,Winter,Zen") v.push(`after the rename the dialog lists ${await named()}`);
          const names = (await http("GET", "/playlist/names")).json; if (names.join() !== "Night,Ocean,Winter,Zen") v.push(`/playlist/names ${names}`);
          if ((await page(`return document.querySelector(".pl-name.sel")?.textContent;`)) !== "Zen") v.push("the renamed row is no longer picked");
          if ((await size()) !== box0) v.push(`the dialog moved or resized: ${box0} → ${await size()}`);
          await shot(`dialog-renamed-${mode}`);
          if (motion) {
            await openLoad(true, NAMES, { glows: false, liveWallpaperBehindAllTabs: true });
            if (!(await js(`document.documentElement.matches(".no-glow.bg-live")`))) v.push("no-glow / bg-live never went on — proved nothing");
            await clickOn('.pl-modal [aria-label="Rename Night"]'); await sleep(500); await shot("dialog-noglow-bglive");
          }
          return v;
        } finally { await setSettings({ morphs: true, glows: true, liveWallpaperBehindAllTabs: false }); }
      });
      await cell(`dialog:delete:${mode}`, async () => {
        const v = [];
        try {
          await openLoad(motion, NAMES);
          const box0 = await size(), d0 = (await http("GET", "/library/undo-depth")).json.depth;
          await shot(`dialog-open-${mode}`);
          v.push(...await buttonsShown(NAMES, ["Rename", "Delete"]));
          const g = await during({ gone: rowOf("Night"), under: rowOf("Ocean") }, () => clickOn('.pl-modal [aria-label="Delete Night"]'), 1100, `dialog-delete-mid-${mode}`);
          v.push(...judge("the deleted row", g.gone, { leave: true, still: !motion }), ...travel("the row under it", g.under, motion));
          const kb = await page(`return document.activeElement?.closest(".pl-row")?.dataset.name ?? null;`);
          if (kb !== "Ocean") v.push(`after the delete the keyboard is on ${JSON.stringify(kb)}, want the next row (Ocean)`);
          for (const n of ["Autumn", "Ocean", "Winter"]) {
            if (n !== "Winter") { await clickOn(`.pl-modal [aria-label="Delete ${n}"]`); await sleep(500); continue; }
            const e = await during({ words: '.pl-modal [data-empty="saved-playlists"]' }, () => clickOn(`.pl-modal [aria-label="Delete ${n}"]`), 1100);
            v.push(...judge("the empty words", e.words, { appear: true }));
          }
          if ((await size()) !== box0) v.push(`the dialog moved or resized: ${box0} → ${await size()}`);
          await shot(`dialog-empty-${mode}`);
          const left = (await http("GET", "/playlist/names")).json; if (left.length) v.push(`still saved: ${left}`);
          const d1 = (await http("GET", "/library/undo-depth")).json.depth; if (d1 !== d0 + 4) v.push(`${d1 - d0} Undo steps for 4 deletes`);
          // Undo takes the pointer from the first frame of the dialog's exit, and a click then counts. What each press lands on is
          // noted by a listener; no click is made twice: one that undoes nothing is a failure
          const shut = await page(`${HIT} window.__presses = [];
            addEventListener("mousedown", (e) => window.__presses.push({ on: e.target.closest(${JSON.stringify(UNDO)}) ? "the Undo button" : nameOf(e.target), closing: !!document.querySelector(".modal-backdrop") }), true);
            [...document.querySelectorAll(".pl-modal button")].find((b) => b.textContent === "Cancel").click(); await new Promise((r) => requestAnimationFrame(r));
            return { closing: !!document.querySelector(".modal-backdrop"), under: under(document.querySelector(${JSON.stringify(UNDO)})) };`);
          if (!shut.closing) v.push("the dialog was gone a frame after Cancel — proved nothing");
          if (shut.under !== "itself") v.push(`the closing dialog covers Undo: a pointer there hits ${shut.under}`);
          const depth = async () => (await http("GET", "/library/undo-depth")).json.depth;
          for (let i = 1, d = d1; i <= 4; i++, d--) {
            await clickOn(UNDO);
            if (await until(async () => (await depth()) === d - 1, 3000) === null) { v.push(`Undo ${i} of 4 changed nothing (${d} steps before, ${await depth()} after): the press landed on ${(await js("window.__presses.at(-1)"))?.on ?? "nothing"}`); break; }
          }
          const first = await js("window.__presses[0]");
          if (motion && !first?.closing) v.push("the dialog was gone before the first Undo click — proved nothing");
          const back = (await http("GET", "/playlist/names")).json; if (back.join() !== NAMES.join()) v.push(`after 4 Undos: ${back}`);
          await page(`document.querySelector('.playlist-bar-head [title="Load playlist"]').click();`);
          await until(async () => (await named()).join() === NAMES.join(), 3000);
          if ((await named()).join() !== NAMES.join()) v.push(`after 4 Undos the dialog lists ${await named()}`);
          return v;
        } finally { await setSettings({ morphs: true }); }
      });
    }
    // the page's reads (m GET: the answer is kept) or saves (m POST: not sent yet) of the bar wait here until __let(); every
    // request to a playlist's rename is noted, and the last bar posted. `first`: only the first of them waits
    const holdBar = (m, first = false) => page(`const f = window.fetch.bind(window), held = window.__held = []; window.__renames = 0; let on = true;
      window.__let = () => { on = false; for (const go of held) go(); };
      window.fetch = async (u, o = {}) => { const p = String(u).split("?")[0], m = (o.method || "GET").toUpperCase();
        if (p.endsWith("/playlist/rename")) window.__renames++;
        if (p.endsWith("/playlist/state") && m === "POST") window.__posted = JSON.parse(o.body);
        if (!on || !p.endsWith("/playlist/state") || m !== "${m}") return f(u, o);
        window.__asked?.(); if (${first}) on = false;
        if (m === "POST") { await new Promise((go) => held.push(go)); return f(u, o); }
        const r = await f(u, o), t = await r.text(); await new Promise((go) => held.push(go));
        return new Response(t, { status: r.status, headers: r.headers }); };`);
    const heldOne = () => until(() => js("window.__held.length > 0"), 5000);
    const barNow = async () => (await http("GET", "/playlist/state")).json;
    await cell("bar:heldRead", async () => {
      const v = [];
      try {
        await open();
        await page(`document.querySelector('.playlist-bar-head [title="Playlist settings"]').click();`); await sleep(600);
        const box = `[...document.querySelectorAll(".modal label.ck")].find((l) => l.textContent.includes("Override global rotation"))?.querySelector("input")`;
        if ((await js(`${box}?.checked`)) !== true) return ["the playlist's own rotation isn't ticked — proved nothing"];
        await holdBar("GET");
        await post("/playlist/state", { name: null }); // from outside the page: it reads the bar again
        if (await heldOne() === null) return ["the page never read the bar again — proved nothing"];
        await js(`${box}.click()`);
        if (await until(async () => (await barNow()).settings.overrideGlobalSettings === false, 5000) === null) return ["the edit was never saved — proved nothing"];
        await js("window.__let()"); await sleep(600);
        if ((await js(`${box}.checked`)) !== false) v.push("the older answer put the setting back on the page");
        await js(`document.querySelector(".pl-item .pl-remove").click()`);
        if (await until(async () => (await barNow()).videoPaths.length === K.length - 1, 5000) === null) return [...v, "the second edit was never saved — proved nothing"];
        if ((await barNow()).settings.overrideGlobalSettings !== false) v.push("the next save posted the old setting back");
        return v;
      } finally { await open(); }
    });
    await cell("bar:waitingEdit", async () => {
      const v = [];
      try {
        await open();
        await page(`document.querySelector('.playlist-bar-head [title="Playlist settings"]').click();`); await sleep(600);
        const box = `[...document.querySelectorAll(".modal label.ck")].find((l) => l.textContent.includes("Override global rotation"))?.querySelector("input")`;
        if ((await js(`${box}?.checked`)) !== true) return ["the playlist's own rotation isn't ticked — proved nothing"];
        await holdBar("GET");
        // unticked, then ticked and unticked again every 40 ms: its save is still waiting whenever the page reads the bar
        await page(`${box}.click(); const t = setInterval(() => { ${box}.click(); ${box}.click(); }, 40);
          window.__asked = () => { clearInterval(t); window.__asked = null; };`);
        if ((await js(`${box}.checked`)) !== false) return ["the click didn't untick it — proved nothing"];
        await post("/playlist/state", { name: null }); // from outside the page: it reads the bar again
        if (await heldOne() === null) return ["the page never read the bar again — proved nothing"];
        if (await until(async () => (await barNow()).settings.overrideGlobalSettings === false, 5000) === null) return ["the edit was never saved — proved nothing"];
        await js("window.__let()"); await sleep(600);
        if ((await js(`${box}.checked`)) !== false) v.push("the older answer put the setting back on the page");
        return v;
      } finally { await open(); }
    });
    for (const kind of ["sync", "pass"]) await cell(`bar:oldRead:${kind}`, async () => {
      const d = win.webContents.debugger; if (!d.isAttached()) d.attach("1.3");
      await d.sendCommand("Page.enable");
      const { identifier } = await d.sendCommand("Page.addScriptToEvaluateOnNewDocument", { source: `(() => { const W = window.WebSocket, socks = window.__socks = [];
        window.WebSocket = class extends W { constructor(...a) { super(...a); socks.push(this); } }; })()` });
      try {
        await open(); await openLoad(true, ["Autumn", "Night"]);
        await post("/playlist/state", { name: "Autumn" }); await sleep(600); // the page has read it
        await holdBar("GET", true);
        if (kind === "sync") await post("/playlist/state", { name: "Autumn" });
        else await js("window.__socks.forEach((s) => s.close())"); // it opens again after 1 s, and the page reads everything
        if (await heldOne() === null) return ["the page never read the bar again — proved nothing"];
        await clickOn('.pl-modal [aria-label="Rename Autumn"]'); await sleep(400);
        await win.webContents.insertText("Zen"); await sleep(100); key("Enter");
        if (await until(async () => (await named()).includes("Zen"), 5000) === null) return ["the dialog never showed the new name — proved nothing"];
        await js("window.__let()"); await sleep(600);
        await js(`document.querySelector(".pl-item .pl-remove").click()`);
        if (await until(() => js("!!window.__posted"), 5000) === null) return ["the edit was never saved — proved nothing"];
        const name = await js("window.__posted.name");
        return name === "Zen" ? [] : [`the answer asked before the rename put ${name} back: the next save posted it`];
      } finally { await d.sendCommand("Page.removeScriptToEvaluateOnNewDocument", { identifier }); await open(); }
    });
    await cell("bar:lateSave", async () => {
      const v = [];
      try {
        await open(); await openLoad(true, ["Autumn", "Night"]);
        await holdBar("POST");
        await js(`document.querySelector(".pl-item .pl-remove").click()`);
        if (await heldOne() === null) return ["the edit's save was never sent — proved nothing"];
        await clickOn('.pl-modal [aria-label="Rename Autumn"]'); await sleep(400);
        await win.webContents.insertText("Zen"); await sleep(100); key("Enter");
        if (await until(() => js("window.__renames > 0"), 800) !== null) v.push("the rename was sent while a save of the bar was still on its way");
        await js("window.__let()");
        if (await until(async () => (await http("GET", "/playlist/names")).json.join() === "Night,Zen", 5000) === null) v.push("the rename never came after the save");
        if ((await barNow()).videoPaths.length !== K.length - 1) v.push("the held save never landed");
        return v;
      } finally { await open(); }
    });
    await cell("bar:says", async () => {
      const v = [], d = win.webContents.debugger, second = `document.querySelectorAll(".pl-item")[1]`;
      try {
        await open();
        if (!d.isAttached()) d.attach("1.3");
        const ax = async (selector) => {
          const { root } = await d.sendCommand("DOM.getDocument", { depth: 0 });
          const { nodeId } = await d.sendCommand("DOM.querySelector", { nodeId: root.nodeId, selector });
          if (!nodeId) return null;
          const { nodes } = await d.sendCommand("Accessibility.getPartialAXTree", { nodeId, fetchRelatives: false });
          const n = nodes.find((x) => !x.ignored); return n ? { name: n.name?.value ?? "", says: n.description?.value ?? "" } : null;
        };
        const t = await page(`const e = ${second}; return e ? { key: e.dataset.key, title: e.dataset.title } : null;`);
        if (!t?.title) return ["the bar has no second item with a title — proved nothing"];
        // near, and skipped as a far one is (hooks/useFarItems.ts marks those; the short bar has none of its own)
        for (const where of ["near", "far"]) {
          await page(`${where === "far" ? `${second}.dataset.far = ""` : `delete ${second}.dataset.far`};`); await sleep(200);
          const cv = await js(`getComputedStyle(${second}).contentVisibility`);
          if (where === "far" && cv !== "hidden") v.push(`the far item's contents aren't skipped (${cv}) — proved nothing for it`);
          const a = await ax(".pl-item:nth-child(2)");
          console.log(`        ${where}: ${JSON.stringify(a)}`);
          if (!a) { v.push(`${where}: the item isn't in the accessibility tree`); continue; }
          if (!a.name.includes(t.title)) v.push(`${where}: its name is ${JSON.stringify(a.name)}, without the title ${JSON.stringify(t.title)}`);
          if (!/remove from playlist/i.test(a.says) || !/Tab.*Enter/.test(a.says)) v.push(`${where}: nothing says that it can be removed and how: ${JSON.stringify(a.says)}`);
        }
        await page(`delete ${second}.dataset.far;`);
        // what it says is true: from the item, Tab then Enter
        const n0 = (await barNow()).videoPaths.length;
        win.focus(); await page(`${second}.focus();`);
        key("Tab"); await sleep(200);
        const on = await page(`const a = document.activeElement; return { remove: !!a?.matches(".pl-remove"), key: a?.closest(".pl-item")?.dataset.key ?? null };`);
        if (!on.remove || on.key !== t.key) return [...v, `Tab from the item went to ${JSON.stringify(on)}, not its remove button`];
        for (const e of [{ type: "keyDown", keyCode: "Return" }, { type: "char", keyCode: "\r" }, { type: "keyUp", keyCode: "Return" }]) win.webContents.sendInputEvent(e);
        if (await until(async () => (await barNow()).videoPaths.length === n0 - 1, 4000) === null) v.push("Enter on its remove button removed nothing");
        else if ((await barNow()).videoPaths.includes(t.key)) v.push("another item was removed");
        return v;
      } finally { await open(); }
    });
    await cell("bar:saveFails", async () => {
      const v = [];
      try {
        await open();
        await page(`const f = window.fetch.bind(window); window.__fail = 500; window.__failed = 0; window.__reads = 0; window.__said = [];
          new MutationObserver(() => { for (const l of document.querySelectorAll(".st-lines > *")) if (/playlist change/i.test(l.textContent) && window.__said.at(-1) !== l.textContent) window.__said.push(l.textContent); })
            .observe(document.body, { childList: true, subtree: true, characterData: true });
          window.fetch = async (u, o = {}) => { const bar = String(u).split("?")[0].endsWith("/playlist/state"), post = (o.method || "GET").toUpperCase() === "POST";
            if (bar && post && window.__fail) { window.__failed++; return new Response(JSON.stringify({ error: "the probe's disk is full" }), { status: window.__fail, headers: { "Content-Type": "application/json" } }); }
            const r = await f(u, o); if (bar && !post) window.__reads++; return r; };`);
        const items = () => js(`document.querySelectorAll(".pl-item").length`), saved = async () => (await barNow()).videoPaths.length, n = K.length;
        const drop = () => js(`document.querySelector(".pl-item .pl-remove").click()`);
        await drop();
        if (await until(() => js("window.__failed > 0"), 3000) === null) return ["no save of the edit was tried — proved nothing"];
        await post("/playlist/state", { name: null }); // from outside the page: it reads the bar again
        if (await until(() => js("window.__reads > 0"), 3000) === null) return ["the page never read the bar again — proved nothing"];
        await sleep(700);
        if (await items() !== n - 1) v.push(`a read put the old list back: ${await items()} items, want ${n - 1}`);
        if (await saved() !== n) return [...v, "the failed save got through — proved nothing"];
        if (await until(() => js("window.__said.length > 0"), 12000) === null) v.push("never said that the edit isn't saved");
        await sleep(300); await shot("bar-save-fails");
        await js("window.__fail = 0");
        if (await until(async () => await saved() === n - 1, 12000) === null) v.push("the edit was never saved though saves work again");
        await sleep(500);
        if (await items() !== n - 1) v.push(`saved, the bar shows ${await items()} items, want ${n - 1}`);
        await js("window.__fail = 400; window.__failed = 0"); await drop();
        if (await until(() => js("window.__failed > 0"), 3000) === null) return [...v, "no save of the second edit was tried — proved nothing"];
        if (await until(async () => await items() === n - 1, 3000) === null) v.push(`refused, the bar shows ${await items()} items, want the ${n - 1} saved`);
        await sleep(1800); await shot("bar-save-refused");
        const said = await js("window.__said"), tries = await js("window.__failed");
        console.log(`        said ${JSON.stringify(said)}`);
        if (JSON.stringify(said) !== JSON.stringify(["Playlist change not saved yet: the probe's disk is full. Trying again.", "Couldn't save the playlist change: the probe's disk is full"])) v.push(`said ${JSON.stringify(said)}`);
        if (tries !== 1) v.push(`a refused save was sent ${tries} times`);
        return v;
      } finally { await open(); }
    });
    for (const mode of ["on", "off", "reduced"]) {
      await cell(`dialog:close:${mode}`, async () => {
        const v = [], J = JSON.stringify;
        const emu = async (on) => { const d = win.webContents.debugger; if (!d.isAttached()) d.attach("1.3");
          await d.sendCommand("Emulation.setEmulatedMedia", { features: [{ name: "prefers-reduced-motion", value: on ? "reduce" : "" }] }); };
        const press = (x, y, clickCount) => { move(x, y); for (const type of ["mouseDown", "mouseUp"]) win.webContents.sendInputEvent({ type, x: Math.round(x), y: Math.round(y), button: "left", clickCount }); };
        const gone = () => until(async () => !(await js(`!!document.querySelector(".modal-backdrop")`)), 3000);
        try {
          await setSettings({ morphs: mode !== "off" }); await emu(mode === "reduced");
          await open(); await post("/stop");
          if ((await js(`document.documentElement.classList.contains("no-motion")`)) !== (mode !== "on")) return [":root.no-motion doesn't follow the setting — proved nothing"];
          for (const title of ["Save playlist", "Playlist settings"]) {
            const btn = `document.querySelector('.playlist-bar-head [title=${J(title)}]')`;
            await page(`${btn}.click();`); await sleep(900);
            // closed by a click on its backdrop, watched on every frame until it is gone
            const fr = await page(`${HIT} const frames = [], t0 = performance.now(), before = under(document.querySelector(".modal"));
              document.querySelector(".modal-backdrop").click();
              await new Promise((res) => { const f = () => { const b = document.querySelector(".modal-backdrop"), ms = Math.round(performance.now() - t0); if (!b || ms > 3000) { res(); return; }
                const r = b.querySelector(".modal").getBoundingClientRect(), e = hitAt(r.x + r.width / 2, r.y + r.height / 2), u = under(${btn});
                frames.push([ms, b.contains(e) ? "the closing dialog" : "the page", u]); requestAnimationFrame(f); }; requestAnimationFrame(f); });
              return { before, frames };`);
            console.log(`        ${title}: ${fr.frames.length} frames closing, the last at ${fr.frames.at(-1)?.[0]} ms`);
            if (fr.before !== "itself") v.push(`${title}: open, a pointer on it hits ${fr.before} — proved nothing`);
            if (fr.frames.length < 3) v.push(`${title}: only ${fr.frames.length} frames of its closing seen — proved nothing`);
            const bad = fr.frames.find((f) => f[1] !== "the page" || f[2] !== "itself");
            if (bad) v.push(`${title}: ${bad[0]} ms into its closing a pointer hits ${bad[1]}, and on the bar's button ${bad[2]}`);
            // opened again while it closes: it is the same one, and takes the pointer again
            await page(`${btn}.click();`); await sleep(900);
            const re = await page(`${HIT} const b = document.querySelector(".modal-backdrop"), raf = () => new Promise((r) => requestAnimationFrame(r));
              b.click(); await raf(); await raf(); const closing = b.isConnected && under(b.querySelector(".modal")) !== "itself";
              ${btn}.click(); await raf(); return { closing, same: document.querySelector(".modal-backdrop") === b, under: under(document.querySelector(".modal")) };`);
            if (!re.closing || !re.same) v.push(`${title}: not opened again while it was closing (${J(re)}) — proved nothing`);
            if (re.under !== "itself") v.push(`${title}: opened again while closing, a pointer on it hits ${re.under}`);
            await sleep(900);
            if ((await page(`${HIT} return under(document.querySelector(".modal"));`)) !== "itself") v.push(`${title}: opened again, it doesn't stay open and take the pointer`);
            // a real click on the button that closes it (Close sits at the end of a body that scrolls)
            const x = await page(`${HIT} const b = [...document.querySelectorAll(".modal .modal-actions .btn")].find((e) => /^(Cancel|Close)$/.test(e.textContent.trim()));
              if (!b) return null; b.scrollIntoView({ block: "nearest" }); await new Promise((r) => requestAnimationFrame(r));
              const r = b.getBoundingClientRect(); return [r.x + r.width / 2, r.y + r.height / 2, under(b)];`);
            if (x?.[2] !== "itself") { v.push(`${title}: a pointer on its Cancel / Close hits ${x ? x[2] : "nothing: it has none"}`); break; }
            press(x[0], x[1], 1);
            if (await gone() === null) { v.push(`${title}: opened again, a click on its Cancel / Close doesn't close it`); break; }
          }
          // a double-click beside the panel, over a Library card; on a fresh page, so a dialog the steps above left open can't
          // cover it. The card: the clip's farthest from the window's middle, scrolled into view before the dialog opens
          await open(); await post("/stop");
          if (await until(async () => (await plays()) === null, 3000) === null) return [...v, "something still plays after Stop — proved nothing"];
          if (await js(`!!document.querySelector(".modal-backdrop")`)) return [...v, "a dialog is open on a fresh page — proved nothing"];
          const card = await page(`const mid = innerWidth / 2, x = (e) => { const r = e.getBoundingClientRect(); return Math.abs(r.x + r.width / 2 - mid); };
            const c = [...document.querySelectorAll(".card.lib")].filter((e) => ${J(K)}.includes(e.dataset.key)).sort((a, b) => x(b) - x(a))[0];
            c?.scrollIntoView({ block: "center" }); return c?.dataset.key ?? null;`);
          await sleep(400);
          await page(`document.querySelector('.playlist-bar-head [title="Save playlist"]').click();`); await sleep(900);
          const spot = await page(`${HIT} const e = [...document.querySelectorAll(".card.lib")].find((c) => c.dataset.key === ${J(card)}); if (!e) return { at: null };
            const r = e.querySelector(".thumb-wrap").getBoundingClientRect(), x = r.x + r.width / 2, y = r.y + r.height / 2, [top, next] = document.elementsFromPoint(x, y);
            return { at: [Math.round(x), Math.round(y)], ok: !!top?.classList.contains("modal-backdrop") && e.contains(next), top: nameOf(top), next: nameOf(next), window: innerWidth + "x" + innerHeight };`);
          console.log(`        the double-click: ${J(spot)}`);
          await shot(`dialog-close-${mode}`);
          if (!spot.ok) return [...v, `the Library card ${J(card)} doesn't show beside the dialog (${J(spot)}) — proved nothing`];
          const at = spot.at;
          await page(`window.__downs = []; addEventListener("mousedown", (e) => window.__downs.push(!!e.target.closest(".card.lib")), true);`);
          press(at[0], at[1], 1); await sleep(120); press(at[0], at[1], 2); await sleep(1200);
          const downs = await js("window.__downs");
          if (downs.join() !== "false,true") v.push(`the double-click's presses landed on a card: ${downs}, want the backdrop, then the card — proved nothing`);
          if (await js(`!!document.querySelector(".modal-backdrop")`)) v.push("the double-click beside the dialog left it open");
          if ((await plays()) !== null) v.push(`the double-click that closed the dialog played the card behind it (${await plays()})`);
          press(at[0], at[1], 1);
          if (await until(async () => (await plays()) !== null, 6000) === null) v.push("a new click on that card plays nothing — the check above proved nothing");
          return v;
        } finally { await emu(false); await setSettings({ morphs: true }); await post("/stop"); }
      });
    }
    // EaseNumber on the bar's count: a step of one rolls, a jump counts through the numbers between; the playlist is changed
    // from outside (the backend's playlist-changed event), as another window or the CLI would
    for (const mode of ["on", "off", "reduced"]) {
      await cell(`text:count:${mode} — the playlist bar's count rolls and counts in place (motion ${mode}), never a pop`, async () => {
        const v = [], J = JSON.stringify, CNT = ".playlist-bar-count";
        const emu = async (on) => { const d = win.webContents.debugger; if (!d.isAttached()) d.attach("1.3");
          await d.sendCommand("Emulation.setEmulatedMedia", { features: [{ name: "prefers-reduced-motion", value: on ? "reduce" : "" }] }); };
        const count = () => page(`return document.querySelector(${J(CNT)})?.textContent ?? null`);
        const set = (n) => post("/playlist/state", { videoPaths: K.slice(0, n), settings: null, name: null });
        const seen = (fr) => fr.map((f) => f[1]).filter((x, i, a) => x != null && x !== a[i - 1]).join(" ");
        const change = async (n, shotAs) => {
          const fr = page(`return await ${SWAP_SAMPLE(CNT, 1200)}`);
          await sleep(200); await set(n);
          if (shotAs) { await sleep(110); await shot(shotAs); }
          return fr;
        };
        try {
          await setSettings({ morphs: mode !== "off" }); await emu(mode === "reduced");
          await win.loadURL(withToken(U + "/"));
          for (let i = 0; i < 100 && (await count()) !== String(K.length); i++) await sleep(100);
          // the first count (0 → n on load) has settled: the box holds its own words again
          for (let i = 0; i < 50 && !(await page(`return !!document.querySelector(${J(CNT + " .swaptxt")})`)); i++) await sleep(100);
          await sleep(700);
          if ((await count()) !== String(K.length)) return [`the bar's count reads ${J(await count())}, want ${K.length} — proved nothing`];
          if ((await page(`return document.documentElement.classList.contains("no-motion")`)) !== (mode !== "on")) return [":root.no-motion doesn't follow the setting — proved nothing"];
          const motion = mode === "on", n = K.length;
          const roll = await change(n - 1, motion ? `text-count-${mode}` : null);
          v.push(...judgeSwap(`${mode}: ${n} → ${n - 1}`, roll, String(n), String(n - 1), { motion, morph: false }));
          console.log(`        roll: ${seen(roll)}; new line opacity ${brief(roll.map((f) => [f[0], f[2]]))}`);
          const down = await change(0);
          v.push(...judgeCount(`${mode}: ${n - 1} → 0`, down, n - 1, 0, { motion }));
          console.log(`        down: ${seen(down)}`);
          const up = await change(n);
          v.push(...judgeCount(`${mode}: 0 → ${n}`, up, 0, n, { motion }));
          console.log(`        up: ${seen(up)}`);
          if ((await count()) !== String(n)) v.push(`at the end the count reads ${J(await count())}, want ${n}`);
          return v;
        } finally { await emu(false); await setSettings({ morphs: true }); await post("/playlist/state", { videoPaths: K, settings: null, name: null }); }
      });
    }
  } catch (e) {
    results.push({ name: "setup", v: [e.message] });
    console.log(`ERROR setup: ${e.message}`);
  }
  const fail = results.filter((r) => r.v.length).length;
  console.log(`PLBAR pass=${results.length - fail} fail=${fail}`);
  fs.writeFileSync(path.join(OUT, "plbar.json"), JSON.stringify(results, null, 1));
  app.exit(fail ? 1 : 0);
});
