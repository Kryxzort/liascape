// The top bar's screen carousel (app/ui/src/components/ScreenCarousel.tsx) and what follows its selection, the playlist bar too —
// `scripts/test-ui-matrix.sh --probe probe-screens.js` (the matrix's hermetic stack: private backend + a headless
// liascape-player with two outputs, VIRTUAL-1 640×360 and VIRTUAL-2 320×180 + this tree's UI). Real wheel and key events
// (sendInputEvent); outputs come and go through the player's socket (player-ctl.js).
//   screens:car:order      the entries are each screen in the backend's order, then "All screens", which is selected; a dot each;
//                          the arrows named; All's tooltip says which screen follows and which has its own; Stop reads "Stop all"
//   screens:car:wheel      one wheel notch over it moves one entry, a touchpad's small deltas one per 60 px, wrapping at both ends;
//                          the grid under the bar doesn't scroll
//   screens:car:keys       ArrowRight / ArrowLeft while it has focus move one entry, wrapping; the grid's focus doesn't move
//   screens:car:single     one screen left: a chip without arrows, dots or All, Stop reads "Stop"; plugged back: three entries
//   screens:car:singleOwn  VIRTUAL-1 with its own wallpaper, the selection on All, VIRTUAL-2 unplugged: the selection is that screen
//                          (its item marked, a click changes its own wallpaper alone, no unplugged screen's setup touched), after
//                          a reload too; back on All while it follows All; nothing of it is kept as the user's pick; plugged back:
//                          the earlier selection
//   screens:car:unplugged  the selected screen unplugged with two others left: the selection moves to All within 2 s; plugged back:
//                          that screen selected again
//   screens:car:picked     the selection is kept over a reload
//   screens:apply:screen   VIRTUAL-2's screen selected, a click on a card: that output shows it, the other keeps its source; the
//                          card is marked playing; All selected: the mark moves to All's wallpaper
//   screens:apply:all      All selected, a click on another card: both outputs show it, every screen follows All again and its
//                          ring is that card
//   screens:apply:download VIRTUAL-2's screen selected, a Browse card double-clicked and the carousel moved to All while it still
//                          downloads: VIRTUAL-2 alone shows it when it's here, VIRTUAL-1 keeps its source and still follows All
//   screens:apply:refused  a scene downloaded for a screen without scenes: downloaded, every output as it was, the card says why
//                          with that screen's name and a Retry; one unplugged before the end: "isn't connected", nothing plays
//   screens:ring:reload    a page loaded while a screen has its own wallpaper marks it for that selection, with no event since
//   screens:bar:follows    a screen following All selected: the playlist bar lists All's items, its chip says "All screens", its
//                          tooltip that the screen follows; the head's controls don't move
//   screens:bar:own        Play there: that screen's own program and its own copy of the list, under the list's name, the chip its
//                          name; an item taken off or clicked is that screen's alone; All's bar unchanged; an item clicked on All
//                          plays everywhere
//   screens:bar:edit       an edit on a screen's bar saves that bar alone; another client's save of a bar not shown changes nothing
//                          here, one of the shown bar comes whole (list, settings, name)
//   screens:bar:switchMidSave  an edit and the switch in the same moment, and an edit while the picked bar is still being read (held):
//                          each is saved to the bar it was made in
//   screens:bar:slowRead   a list that comes after another screen was picked is dropped; a reload opens on the selected screen's bar
//   screens:bar:single     one screen left: no chip, no gap where it was, the line as ever; the chip fades and the controls after it glide,
//                          both ways; that screen on its own wallpaper: its own list, marks and plain line, back to All's with it
//   screens:bar:unplugged  the picked screen unplugged and plugged back, another two left: the bar goes to All's and back, each edit
//                          made just before or while the list is read (held) saved to the bar it was made in
//   screens:bar:look       a switch rolls the chip's name over (motion off: cross-fades in place), moving nothing beside it; ringed
//                          when the list is a screen's own; bg-live: the name shadowed. screens-bar-look-*.png
//   screens:status:perScreen  the line names each screen and what it shows, "All · …" while every one follows; whole in its tooltip;
//                          the head's controls and height stay put whatever it says. On All the card and the tile marked are
//                          what the followers play, none once every screen has its own; Stop stops them then too
//   screens:car:look       a step slides the old face out and the new one in the step's way, both cross-fading, for next and
//                          previous; motion off they only fade; no-glow: no glow on the selected dot; bg-live: the name shadowed;
//                          the step moves nothing else in the bar. screens-car-*.png (the bar, mid-slide and after)
//   screens:car:room:<w>   the fullest bar (Undo and Stop showing) at 1360 / 1200 / 1000 / 880 / 761 px on every tab: one row, nothing
//                          out of the window or over another control. screens-room-<page>-<w>.png
// Exit 1 on any FAIL. LIASCAPE_ONLY = a regex over the cell names.
const { app, BrowserWindow } = require("electron");
const { cellGate } = require("./thermal-gate"); // each cell waits while the system SSD is hot (test-ui-matrix.sh). Guard: scripts/test-lock-thermal.sh
const fs = require("fs");
const path = require("path");
const { ctlClient } = require("./player-ctl");

const E = process.env;
const U = E.LIASCAPE_URL;
const { withToken, authHeaders } = require("./api-auth"); // the backend's API token (.claude/rules/backend/api.md § Security)
const OUT = E.LIASCAPE_OUT;
const K = JSON.parse(E.LIASCAPE_CLIPS); // library videoPaths of k1..k4
const ONLY = require("./cell-filter")(E); // --only, and on a parallel stack its share of the cells (cell-filter.js)
const { listing } = require("./cell-list");
const J = JSON.stringify;
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
app.setPath("userData", path.join(OUT, "electron-user-data"));
setTimeout(() => { console.log("ERROR probe-screens: overall timeout"); app.exit(2); }, 15 * 60 * 1000).unref();

const ctl = ctlClient();
async function http(method, p, body) {
  const r = await fetch(U + p, { method, headers: authHeaders({ "Content-Type": "application/json" }), body: body === undefined ? undefined : J(body) });
  let json = null; try { json = await r.json(); } catch { /* empty */ }
  return { status: r.status, json };
}
async function waitFor(pred, ms = 5000, step = 50) {
  const end = Date.now() + ms;
  for (;;) { let r = null; try { r = await pred(); } catch { /* retry */ } if (r) return r; if (Date.now() > end) return null; await sleep(step); }
}

let win;
const rec = require("./failure-recorder").create({ out: OUT }); // a failed cell's last actions, console, screenshot and DOM
const js = (code) => win.webContents.executeJavaScript(`(async () => { ${code} })()`);
const send = (e) => win.webContents.sendInputEvent(e);
const shot = async (name, h = 90) => { const { width } = win.getContentBounds(); const img = await win.webContents.capturePage({ x: 0, y: 0, width, height: h });
  fs.writeFileSync(path.join(OUT, `screens-${name}.png`), img.toPNG()); };
async function clickAt(sel) {
  const r = await js(`const e = ${sel}; if (!e) return null; e.scrollIntoView({ block: "nearest" }); const b = e.getBoundingClientRect(); return { x: Math.round(b.x + b.width / 2), y: Math.round(b.y + b.height / 2) }`);
  if (!r) throw new Error(`nothing to click: ${sel}`);
  send({ type: "mouseMove", ...r }); await sleep(30);
  send({ type: "mouseDown", ...r, button: "left", clickCount: 1 }); send({ type: "mouseUp", ...r, button: "left", clickCount: 1 });
}
const key = async (k) => { send({ type: "keyDown", keyCode: k }); await sleep(30); send({ type: "keyUp", keyCode: k }); await sleep(300); };

const OUTPUTS = [["VIRTUAL-1", 640, 360], ["VIRTUAL-2", 320, 180]];
// (VIRTUAL-3: screens:car:unplugged's own; its setup stays in /screens after it, so the cells count connected screens)
const plug = (name) => { const [, width, height] = [...OUTPUTS, ["VIRTUAL-3", 320, 180]].find((o) => o[0] === name); return ctl.call("headless.add_output", { name, width, height, hz: 60 }).catch(() => {}); };
const unplug = (name) => ctl.call("headless.remove_output", { name });
const screens = async () => (await http("GET", "/screens")).json;
const idOf = async (connector) => (await screens()).screens.find((s) => s.connector === connector)?.id;
// what each output shows: the source on it and that source's path
const shown = async () => { const st = await ctl.call("state"), out = {};
  for (const [name] of OUTPUTS) { const src = (await ctl.call("get", { path: `lay:${name}:main.content` }).catch(() => ({ value: null }))).value;
    out[name] = { src, path: src ? (await ctl.call("get", { path: `${src}.path` }).catch(() => ({ value: null }))).value : null }; }
  return { ...out, switching: (st.transitions ?? []).length }; };
const settled = () => waitFor(async () => { const s = await shown(); return s.switching ? null : s; }, 8000, 100);
const base = (p) => String(p ?? "").split("/").at(-1);

const CAR = `const c = document.querySelector("[data-screen-car]"); if (!c) return null; const chip = c.querySelector(".screen-car-chip");
  return { n: +c.dataset.screenCar, sel: chip.dataset.screenSelected, name: chip.querySelector(".screen-car-face:not(.out) .screen-car-name")?.textContent, title: chip.title,
    label: chip.getAttribute("aria-label"), dots: c.querySelectorAll(".screen-car-dots > i").length, on: [...c.querySelectorAll(".screen-car-dots > i")].findIndex((d) => d.hasAttribute("data-on")),
    arrows: [...c.querySelectorAll(".screen-car-arrow")].map((a) => a.getAttribute("aria-label")), tiles: [...c.querySelectorAll(".screen-car-face:not(.out) [data-tile]")].map((t) => t.dataset.tile),
    stop: document.querySelector(".topbar [aria-label^=Stop]")?.getAttribute("aria-label") ?? null };`;
const car = () => js(CAR);
const playing = () => js(`return [...document.querySelectorAll(".lib-scroll .card.playing")].map((c) => c.querySelector(".lib-title")?.dataset.title)`);
const next = () => clickAt(`document.querySelector('.screen-car [aria-label="Next screen"]')`);
// turn it until `id` is selected
async function pick(id) {
  for (let i = 0; i < 6; i++) { if ((await car())?.sel === id) { await sleep(350); return; } await next(); await sleep(120); }
  throw new Error(`the carousel never reached ${id}: ${J(await car())}`);
}
const pathOf = (t) => K[+t.slice(1) - 1];
const cardSel = (t) => `[...document.querySelectorAll(".lib-scroll .card")].find((c) => c.querySelector(".lib-title")?.dataset.title === ${J(t)})?.querySelector(".thumb-wrap")`;

async function load() {
  await win.loadURL("about:blank");
  await win.loadURL(withToken(U + "/"));
  await waitFor(() => js(`return !!document.querySelector(".tab") && !!document.querySelector("[data-screen-car]") && document.querySelectorAll(".lib-scroll .card").length >= 4`), 10000, 100);
  await sleep(700);
}
// both outputs in, the player on `path` everywhere (every screen following All), nothing switching, the page on All
async function fresh(t = "k1") {
  const have = (await ctl.call("state")).outputs.map((o) => o.name);
  for (const [n] of OUTPUTS) if (!have.includes(n)) await plug(n);
  await waitFor(async () => (await screens())?.screens.filter((s) => s.connected).length === 2, 5000);
  await http("POST", "/apply", { path: pathOf(t) });
  await http("POST", "/screens/picked", { id: "all" });
  if (!(await waitFor(async () => { const s = await shown(); return !s.switching && OUTPUTS.every(([n]) => base(s[n].path) === base(pathOf(t))); }, 9000, 100)))
    throw new Error(`the stack never showed ${t} on both outputs: ${J(await shown())}`);
  await load();
}

const results = [];
const cell = async (name, fn) => {
  if (listing(name)) return;
  if (ONLY && !ONLY.test(name)) return;
  await cellGate();
  let v;
  rec.begin(name);
  try { v = await fn(); } catch (e) { v = [`ERROR ${e.message}`]; }
  if (v.length) await rec.save(v).catch(() => {});
  rec.end();
  results.push({ name, v });
  console.log(`${v.length ? "FAIL" : "PASS"}  ${name}`);
  for (const x of v) console.log(`        - ${x}`);
};

app.whenReady().then(async () => {
  win = new BrowserWindow({ show: true, useContentSize: true, width: 1400, height: 900, webPreferences: { backgroundThrottling: false } });
  rec.attach(win);
  win.focus();
  try {
    await http("POST", "/settings", { morphs: true, glows: true, liveWallpaperBehindAllTabs: false });

    await cell("screens:car:order", async () => {
      const v = []; await fresh();
      const sc = (await screens()).screens.filter((s) => s.connected), c = await car();
      console.log(`        ${J(c)}`);
      if (c.n !== 3 || c.dots !== 3 || c.on !== 2) v.push(`${c.n} entries, ${c.dots} dots, dot ${c.on} on (want 3, 3 and the last)`);
      if (c.sel !== "all" || c.name !== "All screens" || c.label !== "All screens settings") v.push(`it opens on ${c.sel} "${c.name}" (${c.label})`);
      if (J(c.tiles) !== J(sc.map((s) => s.id))) v.push(`All's tiles ${J(c.tiles)} (want each screen in order ${J(sc.map((s) => s.id))})`);
      if (c.title !== sc.map((s) => `${s.name} follows All`).join(" · ")) v.push(`All's tooltip ${J(c.title)}`);
      if (J(c.arrows) !== J(["Previous screen", "Next screen"])) v.push(`the arrows are named ${J(c.arrows)}`);
      if (c.stop !== "Stop all") v.push(`Stop reads ${J(c.stop)} (want "Stop all")`);
      const names = [];
      for (let i = 0; i < 3; i++) { await next(); await sleep(350); names.push((await car()).name); }
      if (J(names) !== J([...sc.map((s) => s.name), "All screens"])) v.push(`Next goes through ${J(names)} (want ${J([...sc.map((s) => s.name), "All screens"])})`);
      await shot("car-all");
      return v;
    });

    await cell("screens:car:wheel", async () => {
      const v = []; await fresh();
      const ids = [...(await screens()).screens.map((s) => s.id), "all"];
      const b = await js(`const r = document.querySelector(".screen-car-chip").getBoundingClientRect(); return { x: Math.round(r.x + r.width / 2), y: Math.round(r.y + r.height / 2) }`);
      const wheel = async (dy) => { send({ type: "mouseWheel", ...b, deltaX: 0, deltaY: dy, wheelTicksY: dy / 120, canScroll: true }); await sleep(350); return (await car()).sel; };
      send({ type: "mouseMove", ...b }); await sleep(100);
      const y0 = await js(`return document.querySelector(".lib-scroll").scrollTop`);
      // (sendInputEvent's deltaY > 0 is a turn up / away: the page sees it negative)
      const down = [await wheel(-120), await wheel(-120), await wheel(-120)];
      if (J(down) !== J([ids[0], ids[1], "all"])) v.push(`three notches down from All: ${J(down)} (want ${J([ids[0], ids[1], "all"])})`);
      const up = [await wheel(120), await wheel(120)];
      if (J(up) !== J([ids[1], ids[0]])) v.push(`two notches up from All: ${J(up)} (want ${J([ids[1], ids[0]])})`);
      const pad = []; for (let i = 0; i < 6; i++) pad.push(await wheel(-20)); // 120 px in all
      if (J(pad) !== J([ids[0], ids[0], ids[1], ids[1], ids[1], "all"])) v.push(`six 20 px touchpad deltas: ${J(pad)} (want a step per 60 px)`);
      if ((await js(`return document.querySelector(".lib-scroll").scrollTop`)) !== y0) v.push("the grid scrolled under it");
      return v;
    });

    await cell("screens:car:keys", async () => {
      const v = []; await fresh();
      const ids = [...(await screens()).screens.map((s) => s.id), "all"];
      const gridAt = () => js(`return [...document.querySelectorAll(".lib-scroll .card")].findIndex((c) => c.matches(".kbd-focus, .focused, .side-shown") ) + "|" + !!document.querySelector(".side-panel")`);
      const g0 = await gridAt();
      await js(`document.querySelector(".screen-car-chip").focus(); return true`);
      const got = [];
      for (const k of ["Right", "Right", "Right", "Left", "Left"]) { await key(k); got.push((await car()).sel); }
      if (J(got) !== J([ids[0], ids[1], "all", ids[1], ids[0]])) v.push(`Right ×3, Left ×2 from All: ${J(got)} (want ${J([ids[0], ids[1], "all", ids[1], ids[0]])})`);
      if ((await gridAt()) !== g0) v.push(`the grid took the keys too: ${g0} → ${await gridAt()}`);
      return v;
    });

    await cell("screens:car:single", async () => {
      const v = []; await fresh();
      await unplug("VIRTUAL-2");
      try {
        if (!(await waitFor(async () => (await car())?.n === 1, 3000))) return [`one screen left: still ${J(await car())}`];
        await sleep(400);
        const c = await car(); console.log(`        ${J(c)}`);
        const left = (await screens()).screens.find((s) => s.connector === "VIRTUAL-1");
        if (c.arrows.length || c.dots || c.name !== left.name) v.push(`one screen: ${J(c)} (want ${J(left.name)} alone, no arrows, no dots)`);
        if (c.stop !== "Stop") v.push(`Stop reads ${J(c.stop)} with one screen`);
        await shot("car-single");
      } finally { await plug("VIRTUAL-2"); }
      if (!(await waitFor(async () => (await car())?.n === 3, 3000))) v.push(`plugged back: ${J(await car())} (want 3 entries)`);
      return v;
    });

    await cell("screens:car:singleOwn", async () => {
      const v = []; await fresh("k1");
      const one = await idOf("VIRTUAL-1"), two = await idOf("VIRTUAL-2"), setup = async (id) => (await screens()).screens.find((x) => x.id === id);
      const marks = async (want, when) => { if (!(await waitFor(async () => J(await playing()) === J(want ? [want] : []), 3000))) v.push(`${when}: ${J(await playing())} is marked (want ${want || "none"})`); };
      const shows = (t) => waitFor(async () => { const x = await shown(); return !x.switching && base(x["VIRTUAL-1"].path) === base(pathOf(t)); }, 8000, 100);
      try {
        await http("POST", "/apply", { path: pathOf("k2"), screen: one });
        await http("POST", "/apply", { path: pathOf("k3"), screen: two });
        if (!(await shows("k2"))) return ["VIRTUAL-1 never showed k2 — proved nothing"];
        await marks("", "both on their own, on All");
        await unplug("VIRTUAL-2");
        if (!(await waitFor(async () => (await car())?.n === 1, 3000))) return [`one screen left: still ${J(await car())}`];
        const was = await setup(two);
        await marks("k2", "VIRTUAL-1 left alone with its own");
        await load(); await marks("k2", "…after a reload");
        await clickAt(cardSel("k4"));
        if (!(await shows("k4"))) v.push(`a click on k4: ${J(await shown())}`);
        await marks("k4", "after the click");
        if ((await setup(one)).follows) v.push("the click put VIRTUAL-1 back on All");
        const is = await setup(two); if (J(is) !== J(was)) v.push(`the click changed VIRTUAL-2's setup: ${J(was)} → ${J(is)}`);
        // following All again, the one screen's selection is All: a click there changes All's wallpaper
        await http("POST", `/screens/${one}`, { follow: true });
        await marks("k1", "VIRTUAL-1 alone, back on All");
        await clickAt(cardSel("k2"));
        if (!(await shows("k2"))) v.push(`a click on k2: ${J(await shown())}`);
        if (!(await setup(one)).follows) v.push("a click while it follows All gave the one screen its own");
        await marks("k2", "after a click on All");
        await sleep(400); if ((await screens()).picked !== "all") v.push(`the backend keeps ${(await screens()).picked} as picked (want all: the user picked nothing)`);
      } finally { await plug("VIRTUAL-2"); }
      if (!(await waitFor(async () => { const c = await car(); return c?.n === 3 && c.sel === "all"; }, 3000))) v.push(`plugged back: ${J(await car())} (want All selected, as before)`);
      return v;
    });

    await cell("screens:car:unplugged", async () => {
      const v = []; await fresh();
      const id = await idOf("VIRTUAL-2");
      try {
        await plug("VIRTUAL-3");
        if (!(await waitFor(async () => (await car())?.n === 4, 5000))) return [`a third screen: ${J(await car())} (want 4 entries) — proved nothing`];
        await pick(id);
        await unplug("VIRTUAL-2");
        if (!(await waitFor(async () => { const c = await car(); return c?.n === 3 && c.sel === "all"; }, 2000))) v.push(`the selected screen went away: ${J(await car())} (want All selected)`);
        await plug("VIRTUAL-2");
        if (!(await waitFor(async () => { const c = await car(); return c?.n === 4 && c.sel === id; }, 3000))) v.push(`plugged back: ${J(await car())} (want ${id} selected again)`);
      } finally { await unplug("VIRTUAL-3").catch(() => {}); await plug("VIRTUAL-2"); }
      return v;
    });

    await cell("screens:car:picked", async () => {
      const v = []; await fresh();
      const id = await idOf("VIRTUAL-2");
      await pick(id); await sleep(500);
      if ((await screens()).picked !== id) v.push(`the backend keeps ${(await screens()).picked} (want ${id})`);
      await load();
      if ((await car()).sel !== id) v.push(`after a reload it opens on ${(await car()).sel} (want ${id})`);
      return v;
    });

    await cell("screens:apply:screen", async () => {
      const v = []; await fresh("k1");
      const before = await settled();
      await pick(await idOf("VIRTUAL-2"));
      if (J(await playing()) !== J(["k1"])) v.push(`a screen following All marks ${J(await playing())} (want k1)`);
      await clickAt(cardSel("k2"));
      const s = await waitFor(async () => { const x = await shown(); return !x.switching && base(x["VIRTUAL-2"].path) === base(pathOf("k2")) ? x : null; }, 8000, 100);
      if (!s) return [...v, `VIRTUAL-2 never showed k2: ${J(await shown())}`];
      if (s["VIRTUAL-1"].src !== before["VIRTUAL-1"].src) v.push(`VIRTUAL-1's source changed: ${before["VIRTUAL-1"].src} → ${s["VIRTUAL-1"].src}`);
      await sleep(400);
      if (J(await playing()) !== J(["k2"])) v.push(`with that screen selected ${J(await playing())} is marked (want k2)`);
      const own = (await screens()).screens.filter((x) => x.connected).map((x) => x.follows);
      if (J(own) !== J([true, false])) v.push(`/screens follows: ${J(own)} (want the first alone)`);
      await shot("apply-screen", 420);
      await pick("all");
      if (J(await playing()) !== J(["k1"])) v.push(`with All selected ${J(await playing())} is marked (want k1)`);
      if (!/has its own/.test((await car()).title)) v.push(`All's tooltip doesn't say a screen has its own: ${J((await car()).title)}`);
      return v;
    });

    await cell("screens:apply:all", async () => {
      const v = []; await fresh("k1");
      const id = await idOf("VIRTUAL-2");
      await http("POST", "/apply", { path: pathOf("k2"), screen: id });
      await waitFor(async () => base((await shown())["VIRTUAL-2"].path) === base(pathOf("k2")), 8000, 100);
      await pick("all");
      await clickAt(cardSel("k3"));
      if (!(await waitFor(async () => { const x = await shown(); return !x.switching && OUTPUTS.every(([n]) => base(x[n].path) === base(pathOf("k3"))); }, 9000, 100)))
        return [`both outputs never showed k3: ${J(await shown())}`];
      const own = (await screens()).screens.filter((x) => x.connected).map((x) => x.follows);
      if (!own.every(Boolean)) v.push(`/screens follows: ${J(own)} (want every screen on All)`);
      if (J(await playing()) !== J(["k3"])) v.push(`${J(await playing())} is marked (want k3)`);
      await pick(id);
      if (J(await playing()) !== J(["k3"])) v.push(`the screen that had its own marks ${J(await playing())} (want k3: it follows again)`);
      return v;
    });

    // Browse on "Wallpaper Engine (Local)" over a folder of this cell's own: one item, `make(dir)` its files. → { title, card }
    const browseLocal = async (kind, pj, make) => {
      const id = `95${String(Date.now()).slice(-7)}`, title = `we-${kind}-${id.slice(-4)}`;
      const we = path.join(E.XDG_CACHE_HOME || path.join(OUT, ".cache"), "liascape", `fake-we-${kind}-${id}`), dir = path.join(we, id);
      fs.mkdirSync(dir, { recursive: true });
      fs.writeFileSync(path.join(dir, "project.json"), J({ ...pj, title }));
      make(dir);
      await http("POST", "/settings", { workshopFolder: we, autoAddWeWallpapersToLibrary: false, allowScenes: true });
      await load();
      const src = (await http("GET", "/sources")).json.findIndex((x) => x.supportsLocalFilter), name = (await http("GET", "/sources")).json[src].name;
      await js(`[...document.querySelectorAll(".tab")].find((t) => t.textContent.trim() === "Browse").click(); return true`); await sleep(600);
      await js(`[...document.querySelectorAll(".pill")].find((p) => p.textContent.trim() === ${J(name)})?.click(); return true`);
      const card = `[...document.querySelectorAll(".scroll:not(.lib-scroll) .card")].find((c) => c.querySelector(".lib-title")?.dataset.title === ${J(title)})`;
      if (!(await waitFor(() => js(`return !!${card}`), 6000, 100))) throw new Error(`no card ${title} on ${name}`);
      await sleep(500);
      return { id, title, card, src, page: pj.type === "scene" ? dir : path.join(dir, pj.file) };
    };
    const localOff = async (s0) => { await http("POST", "/settings", { workshopFolder: s0.workshopFolder, autoAddWeWallpapersToLibrary: s0.autoAddWeWallpapersToLibrary, allowScenes: s0.allowScenes }); };
    const inLibrary = async (title) => (await http("GET", "/library")).json.find((i) => i.title === title);
    const dblClick = async (card) => { await clickAt(`${card}?.querySelector(".thumb-wrap")`);
      const r = await js(`const b = ${card}.querySelector(".thumb-wrap").getBoundingClientRect(); return { x: Math.round(b.x + b.width / 2), y: Math.round(b.y + b.height / 2) }`);
      send({ type: "mouseDown", ...r, button: "left", clickCount: 2 }); send({ type: "mouseUp", ...r, button: "left", clickCount: 2 }); };

    await cell("screens:apply:download", async () => {
      const v = []; const s0 = (await http("GET", "/settings")).json;
      await fresh("k1");
      try {
        const w = await browseLocal("video", { type: "video", file: "v.mp4" }, (d) => fs.copyFileSync(fs.realpathSync(pathOf("k4")), path.join(d, "v.mp4")));
        const before = await settled(), id = await idOf("VIRTUAL-2");
        await pick(id);
        // the download held until the carousel is back on All
        await js(`const f0 = window.fetch; window.__held = []; window.fetch = (u, o) => String(u?.url ?? u).includes("/download") && o?.method === "POST"
          ? new Promise((ok) => window.__held.push(() => ok(f0(u, o)))) : f0(u, o); return true`);
        await dblClick(w.card);
        if (!(await waitFor(() => js(`return window.__held.length`), 3000))) return ["the double-click sent no /download — proved nothing"];
        await pick("all");
        await js(`window.__held.splice(0).forEach((go) => go()); return true`);
        const item = await waitFor(() => inLibrary(w.title), 8000, 100);
        if (!item) return [`${w.title} never reached the library`];
        const s = await waitFor(async () => { const x = await shown(); return !x.switching && base(x["VIRTUAL-2"].path) === base(item.videoPath) ? x : null; }, 8000, 100);
        if (!s) return [...v, `VIRTUAL-2 never showed the download: ${J(await shown())}`];
        if (s["VIRTUAL-1"].src !== before["VIRTUAL-1"].src) v.push(`VIRTUAL-1's source changed: ${J(before["VIRTUAL-1"])} → ${J(s["VIRTUAL-1"])}`);
        const own = (await screens()).screens.filter((x) => x.connected).map((x) => x.follows);
        if (J(own) !== J([true, false])) v.push(`/screens follows: ${J(own)} (want the first alone)`);
        await js(`[...document.querySelectorAll(".tab")].find((t) => t.textContent.trim() === "Library").click(); return true`); await sleep(700);
        if (J(await playing()) !== J(["k1"])) v.push(`with All selected ${J(await playing())} is marked (want k1)`);
        await pick(id);
        if (J(await playing()) !== J([w.title])) v.push(`with that screen selected ${J(await playing())} is marked (want ${w.title})`);
      } finally { await localOff(s0); }
      return v;
    });

    await cell("screens:apply:refused", async () => {
      const v = []; const s0 = (await http("GET", "/settings")).json;
      await fresh("k1");
      const scr = (await screens()).screens.find((x) => x.connector === "VIRTUAL-2");
      try {
        const w = await browseLocal("scene", { type: "scene", file: "scene.json" }, (d) => { fs.writeFileSync(path.join(d, "scene.pkg"), Buffer.alloc(16));
          fs.writeFileSync(path.join(d, "liascape-synthetic.json"), J({ pattern: "solid", rgb: [255, 0, 0], native: [640, 360] })); });
        await http("POST", `/screens/${scr.id}`, { allowScenes: false });
        const before = await settled();
        const same = async (when) => { const x = await shown(); for (const [n] of OUTPUTS) if (x[n].src !== before[n].src) v.push(`${when}: ${n} changed: ${J(before[n])} → ${J(x[n])}`);
          const own = (await screens()).screens.filter((y) => !y.follows).map((y) => y.name); if (own.length) v.push(`${when}: ${J(own)} stopped following All`); };
        await pick(scr.id);
        await dblClick(w.card);
        const note = await waitFor(() => js(`return ${w.card}?.querySelector("[data-card-failed] .dl-failed-text")?.textContent`), 8000, 100);
        const want = `Downloaded. Can't play it: ${scr.name} doesn't allow scenes`;
        if (note !== want) v.push(`the card says ${J(note)} (want ${J(want)})`);
        if (!(await js(`return !!${w.card}?.querySelector("[data-card-failed] [data-retry]")`))) v.push("no Retry on the card");
        if (!(await inLibrary(w.title))) v.push("the scene isn't in the library");
        await sleep(600); await same("refused");
        await shot("apply-refused", 420);
        // the request names a screen that is gone by the time the download is here
        await http("POST", `/screens/${scr.id}`, { allowScenes: true });
        const it = { title: w.title, pageUrl: w.page, thumbnailUrl: "", isScene: true, workshopId: w.id };
        await unplug("VIRTUAL-2");
        await waitFor(async () => !(await screens()).screens.find((x) => x.id === scr.id).connected, 5000);
        const r = await http("POST", "/download", { source: w.src, result: it, apply: true, screen: scr.id });
        if (r.status !== 200 || r.json?.notApplied !== "That screen isn't connected") v.push(`unplugged: ${r.status} ${J(r.json?.notApplied ?? r.json?.error ?? null)} (want 200, "That screen isn't connected")`);
        await sleep(600);
        const x = await shown(); if (x["VIRTUAL-1"].src !== before["VIRTUAL-1"].src) v.push(`unplugged: VIRTUAL-1 changed: ${J(x["VIRTUAL-1"])}`);
      } finally {
        await plug("VIRTUAL-2"); await http("POST", `/screens/${scr.id}`, { allowScenes: true }); await localOff(s0);
      }
      return v;
    });

    await cell("screens:ring:reload", async () => {
      const v = []; await fresh("k1");
      const id = await idOf("VIRTUAL-2");
      await http("POST", "/apply", { path: pathOf("k2"), screen: id });
      await waitFor(async () => { const x = await shown(); return !x.switching && base(x["VIRTUAL-2"].path) === base(pathOf("k2")); }, 8000, 100);
      await load();
      if (J(await playing()) !== J(["k1"])) v.push(`after the reload All marks ${J(await playing())} (want k1)`);
      await pick(id);
      if (J(await playing()) !== J(["k2"])) v.push(`after the reload that screen marks ${J(await playing())} (want k2, its own)`);
      return v;
    });

    // ---- the playlist bar follows the selection (store/playlistBar.ts, components/BarTarget.tsx, BarStatus.tsx)
    const PS = { order: 0, overrideGlobalSettings: true, intervalSeconds: 600, switchWhenVideoEnds: false, maxPlaySeconds: 0, separateSceneTiming: true, switchScenesAfterSeconds: 1800,
      playlistStart: "start_over", transitionEnabled: false, transitionEffectIds: [], transitionDurationMs: 0, transitionDurationMaxMs: 0, transitionShuffle: false };
    const saveBar = (of, titles, name = null, ps = {}) => http("POST", `/playlist/state${of === "all" ? "" : `?screen=${of}`}`, { videoPaths: titles.map(pathOf), settings: { ...PS, ...ps }, name });
    const savedBar = async (of) => { const r = (await http("GET", `/playlist/state${of === "all" ? "" : `?screen=${of}`}`)).json; return { list: (r?.videoPaths ?? []).map((p) => `k${K.indexOf(p) + 1}`).join(" "), name: r?.name || null, settings: r?.settings }; };
    const bar = () => js(`const h = document.querySelector(".playlist-bar-head"), t = h.querySelector(".pl-target:not(.out)"), items = [...document.querySelectorAll(".pl-item:not([data-leaving])")], l = h.querySelector('[data-st=playing]:not(.out)');
      return { of: t?.dataset.barOf ?? null, own: !!t?.hasAttribute("data-own"), chip: t?.querySelector(".xfade > :not([data-off])")?.textContent ?? null, tip: t?.title ?? null,
        list: items.map((e) => e.dataset.title).join(" "), playing: items.filter((e) => e.matches(".playing")).map((e) => e.dataset.title).join(" "), line: l?.textContent ?? null, lineTip: l?.title ?? null,
        h: Math.round(h.getBoundingClientRect().height * 2) / 2, xs: [...h.querySelectorAll(":scope > :not(.pl-tip-slot)")].map((e) => Math.round(e.getBoundingClientRect().x * 2) / 2).join() }`);
    const barIs = (of, list, ms = 3000) => waitFor(async () => { const b = await bar(); return b.of === of && b.list === list ? b : null; }, ms);
    const drop = (t) => `[...document.querySelectorAll(".pl-item:not([data-leaving])")].find((e) => e.dataset.title === ${J(t)}).querySelector(".pl-remove").click();`;
    const turn = (label) => `document.querySelector('.screen-car [aria-label="${label}"]').click();`;
    // All's bar [k1 k2 k3], both outputs on k1; `own`: VIRTUAL-2 on a wallpaper of its own with this bar. → its two screens
    async function bars(own = null, name = null) {
      await saveBar("all", ["k1", "k2", "k3"], name);
      const v2 = await idOf("VIRTUAL-2");
      await fresh("k1");
      await saveBar(v2, own ?? ["k4"], "Old");
      if (own) {
        await http("POST", "/apply", { path: pathOf(own[0]), screen: v2 });
        if (!(await waitFor(async () => { const x = await shown(); return !x.switching && base(x["VIRTUAL-2"].path) === base(pathOf(own[0])); }, 8000, 100))) throw new Error(`VIRTUAL-2 never got its own wallpaper: ${J(await shown())}`);
        await load();
      }
      const sc = (await screens()).screens;
      return { s1: sc.find((x) => x.connector === "VIRTUAL-1"), s2: sc.find((x) => x.connector === "VIRTUAL-2") };
    }
    // a request of the page held until `window.__go(n)` lets the n-th go
    const HOLD = (match) => `const f0 = window.fetch; window.__held = []; window.fetch = (u, o) => { const url = String(u?.url ?? u), post = o?.method === "POST"; return (${match})
      ? new Promise((ok) => window.__held.push(() => ok(f0(u, o)))) : f0(u, o); }; window.__go = () => window.__held.splice(0).forEach((go) => go()); window.__free = () => { window.fetch = f0; window.__go(); }; return true`;

    await cell("screens:bar:follows", async () => {
      const v = [], { s2 } = await bars();
      const a = await barIs("all", "k1 k2 k3");
      if (!a) return [`on All the bar shows ${J(await bar())} (want All's k1 k2 k3)`];
      if (a.chip !== "All screens" || a.own || a.tip) v.push(`on All: ${J(a)} (want "All screens", no tooltip, not marked own)`);
      await pick(s2.id);
      const b = await bar();
      if (b.of !== "all" || b.list !== "k1 k2 k3" || b.chip !== "All screens" || b.tip !== `${s2.name} follows All`) v.push(`a screen following All: ${J(b)} (want All's list and chip, "${s2.name} follows All")`);
      if (b.playing !== "k1") v.push(`its playing mark is on ${J(b.playing)} (want k1)`);
      if (b.xs !== a.xs) v.push(`the head's controls moved with the selection: ${a.xs} → ${b.xs}`);
      return v;
    });

    await cell("screens:bar:own", async () => {
      const v = [], { s1, s2 } = await bars(null, "Evening"), before = await settled();
      await pick(s2.id);
      await clickAt(`document.querySelector(".play-btn")`);
      const b = await barIs(s2.id, "k1 k2 k3", 6000);
      if (!b) return [`played on ${s2.name}, the bar shows ${J(await bar())} (want its own copy of All's list)`];
      if (b.chip !== s2.name || !b.own) v.push(`the chip says ${J(b.chip)}, own ${b.own} (want ${J(s2.name)})`);
      const prog = await waitFor(async () => (await ctl.call("state")).programs?.find((p) => p.id === `prog:${s2.id}`), 5000);
      if (!prog) v.push(`no program prog:${s2.id} on the player`);
      const own = (await screens()).screens.filter((x) => x.connected).map((x) => x.follows);
      if (J(own) !== J([true, false])) v.push(`/screens follows: ${J(own)} (want the first alone)`);
      if ((await savedBar(s2.id)).name !== "Evening") v.push(`its copy is saved as ${J((await savedBar(s2.id)).name)} (want the list's name, "Evening")`);
      if (!(await waitFor(() => js(`return !document.querySelector(".play-btn.starting")`), 6000))) v.push("Play still says Starting 6 s later");
      if ((await shown())["VIRTUAL-1"].src !== before["VIRTUAL-1"].src) v.push("VIRTUAL-1's source changed");
      await js(drop("k2")); await sleep(700);
      const o = await savedBar(s2.id), a = await savedBar("all");
      if (o.list !== "k1 k3" || a.list !== "k1 k2 k3") v.push(`k2 taken off its bar: its own ${o.list}, All's ${a.list} (want k1 k3 and k1 k2 k3)`);
      await shot("bar-own", 420);
      // an item clicked plays that screen's list from it
      await js(`[...document.querySelectorAll(".pl-item:not([data-leaving])")].find((e) => e.dataset.title === "k3").click(); return true`);
      if (!(await waitFor(async () => { const x = await shown(); return !x.switching && base(x["VIRTUAL-2"].path) === base(pathOf("k3")); }, 8000, 100))) v.push(`k3 clicked in its bar: ${J(await shown())}`);
      if ((await shown())["VIRTUAL-1"].src !== before["VIRTUAL-1"].src) v.push("k3 clicked in its bar: VIRTUAL-1's source changed");
      await pick("all");
      const all = await barIs("all", "k1 k2 k3");
      if (!all) return [...v, `back on All the bar shows ${J(await bar())}`];
      if (all.playing !== "k1") v.push(`back on All ${J(all.playing)} is marked (want k1)`);
      // …and one clicked on All plays it everywhere: every screen follows again
      await js(`[...document.querySelectorAll(".pl-item")].find((e) => e.dataset.title === "k2").click(); return true`);
      if (!(await waitFor(async () => { const x = await shown(); return !x.switching && OUTPUTS.every(([n]) => base(x[n].path) === base(pathOf("k2"))); }, 9000, 100))) v.push(`k2 clicked on All: ${J(await shown())}`);
      await pick(s2.id);
      const f = await bar();
      if (f.of !== "all" || f.list !== "k1 k2 k3") v.push(`after a Play on All ${s2.name}'s bar is ${J(f)} (want All's: it follows again)`);
      if (!s1) v.push("no VIRTUAL-1 screen");
      return v;
    });

    await cell("screens:bar:edit", async () => {
      const v = [], { s2 } = await bars(["k2", "k3"]);
      await pick(s2.id);
      if (!(await barIs(s2.id, "k2 k3"))) return [`${s2.name}'s bar shows ${J(await bar())} (want its own k2 k3)`];
      if ((await bar()).playing !== "k2") v.push(`its playing mark is on ${J((await bar()).playing)} (want k2)`);
      await js(drop("k3")); await sleep(700);
      if ((await savedBar(s2.id)).list !== "k2" || (await savedBar("all")).list !== "k1 k2 k3") v.push(`k3 taken off: its bar ${(await savedBar(s2.id)).list}, All's ${(await savedBar("all")).list} (want k2 and k1 k2 k3)`);
      // another client's save of All's bar leaves the shown one alone; one of the shown bar comes with its settings and name
      await saveBar("all", ["k1", "k4"]); await sleep(500);
      if ((await bar()).list !== "k2") v.push(`All's bar saved elsewhere: the shown bar became ${J(await bar())}`);
      await saveBar(s2.id, ["k3", "k4"], "Night", { intervalSeconds: 77 });
      if (!(await barIs(s2.id, "k3 k4"))) v.push(`its bar saved elsewhere: it shows ${J(await bar())} (want k3 k4)`);
      await js(drop("k4")); await sleep(700);
      const s = await savedBar(s2.id);
      if (s.list !== "k3" || s.name !== "Night" || s.settings?.intervalSeconds !== 77) v.push(`the next edit saved ${s.list}, ${J(s.name)}, every ${s.settings?.intervalSeconds} s (want k3, "Night", 77: what the other client saved)`);
      await pick("all");
      if (!(await barIs("all", "k1 k4"))) v.push(`All's bar shows ${J(await bar())} (want k1 k4)`);
      return v;
    });

    await cell("screens:bar:switchMidSave", async () => {
      const v = [], { s2 } = await bars(["k2", "k3"]);
      await pick(s2.id);
      if (!(await barIs(s2.id, "k2 k3"))) return [`${s2.name}'s bar shows ${J(await bar())} — proved nothing`];
      // an edit and the switch in one task: the save is still waiting
      await js(`${drop("k3")} ${turn("Next screen")} return true`);
      if (!(await barIs("all", "k1 k2 k3"))) v.push(`after the switch the bar shows ${J(await bar())} (want All's)`);
      await sleep(600);
      let o = (await savedBar(s2.id)).list, a = (await savedBar("all")).list;
      if (o !== "k2" || a !== "k1 k2 k3") v.push(`k3 taken off ${s2.name}'s bar just before the switch: its bar ${o}, All's ${a} (want k2 and k1 k2 k3)`);
      // the picked bar's list is slow to come: the old bar stays under its own name, and an edit made meanwhile is its own
      await js(HOLD(`!post && url.includes("/playlist/state?screen=")`));
      await js(`${turn("Previous screen")} return true`);
      if (!(await waitFor(() => js(`return window.__held.length`), 2000))) return [...v, "the switch read no bar — proved nothing"];
      const m = await bar();
      if (m.of !== "all" || m.list !== "k1 k2 k3") v.push(`until its list is here: ${J(m)} (want All's, named so)`);
      await js(`${drop("k2")} return true`); await sleep(60);
      await js(`window.__free(); return true`);
      if (!(await barIs(s2.id, "k2"))) v.push(`its list is here: the bar shows ${J(await bar())} (want k2)`);
      await sleep(600);
      o = (await savedBar(s2.id)).list; a = (await savedBar("all")).list;
      if (o !== "k2" || a !== "k1 k3") v.push(`k2 taken off All's bar while the other was read: ${s2.name}'s ${o}, All's ${a} (want k2 and k1 k3)`);
      return v;
    });

    await cell("screens:bar:slowRead", async () => {
      const v = [], { s2 } = await bars(["k2", "k3"]);
      await js(HOLD(`!post && url.includes("/playlist/state?screen=")`));
      await js(`${turn("Previous screen")} return true`);
      if (!(await waitFor(() => js(`return window.__held.length`), 2000))) return ["the switch read no bar — proved nothing"];
      await js(`${turn("Next screen")} return true`); await sleep(200);
      await js(`window.__free(); return true`); await sleep(600);
      const b = await bar();
      if (b.of !== "all" || b.list !== "k1 k2 k3") v.push(`${s2.name}'s list came after All was picked again: the bar shows ${J(b)} (want All's)`);
      await js(drop("k3")); await sleep(600);
      if ((await savedBar("all")).list !== "k1 k2" || (await savedBar(s2.id)).list !== "k2 k3") v.push(`the next edit: All's ${(await savedBar("all")).list}, ${s2.name}'s ${(await savedBar(s2.id)).list} (want k1 k2 and k2 k3)`);
      // a page opened with that screen selected shows its bar
      await pick(s2.id); await sleep(400); await load();
      if (!(await barIs(s2.id, "k2 k3"))) v.push(`after a reload with ${s2.name} selected the bar shows ${J(await bar())}`);
      return v;
    });

    await cell("screens:bar:single", async () => {
      const v = []; await bars();
      const two = await bar();
      const FR = (ms) => `const out = [], t0 = performance.now(); await new Promise((res) => { const f = () => { const t = performance.now() - t0, c = document.querySelector(".pl-target");
          out.push([c ? +(+getComputedStyle(c).opacity).toFixed(3) : null, +document.querySelector(".playlist-bar-count").getBoundingClientRect().x.toFixed(1)]); if (t < ${ms}) requestAnimationFrame(f); else res(); }; requestAnimationFrame(f); }); return out;`;
      const judge = (what, fr) => { const xs = fr.map((f) => f[1]), lo = Math.min(xs[0], xs.at(-1)), hi = Math.max(xs[0], xs.at(-1));
        if (hi - lo < 20) { v.push(`${what}: the count never moved (${xs[0]} → ${xs.at(-1)}) — proved nothing`); return; }
        if (!fr.some((f) => f[0] > 0.05 && f[0] < 0.95)) v.push(`${what}: the chip never fades`);
        if (!xs.some((x) => x > lo + 3 && x < hi - 3)) v.push(`${what}: the controls after the chip jump (${xs[0]} → ${xs.at(-1)}) instead of gliding`); };
      try {
        const out = js(FR(1800)); await unplug("VIRTUAL-2"); const fr = await out;
        judge("the second screen gone", fr);
        const b = await waitFor(async () => { const x = await bar(); return x.of === null ? x : null; }, 3000);
        if (!b) return [...v, `one screen left: the chip stays (${J(await bar())})`];
        if (b.list !== "k1 k2 k3") v.push(`one screen: the bar shows ${b.list}`);
        if (!/^3 wallpapers, every 10m → k1 • Vol /.test(b.line ?? "") || b.lineTip) v.push(`one screen: the line says ${J(b.line)}, tooltip ${J(b.lineTip)} (want the playlist, the volume, no tooltip)`);
        const gap = await js(`const l = document.querySelector(".playlist-bar-label").getBoundingClientRect(), c = document.querySelector(".playlist-bar-count").getBoundingClientRect(); return c.left - l.right`);
        if (Math.abs(gap - 10) > 0.6) v.push(`one screen: ${gap.toFixed(1)} px between the label and the count (want the head's 10: the chip leaves no room behind)`);
      } finally { const inn = js(FR(1800)); await plug("VIRTUAL-2"); judge("a second screen", await inn); }
      if (!(await waitFor(async () => (await bar()).xs === two.xs, 3000))) v.push(`plugged back: the head's controls at ${(await bar()).xs} (were ${two.xs})`);
      // the screen left has its own wallpaper: the bar is its own list with no chip, the line as with any one screen, though All
      // was picked; an edit still waiting when the other goes is All's
      const { s1 } = await bars(); await saveBar(s1.id, ["k2", "k3", "k4"], "Desk");
      await http("POST", "/apply", { path: pathOf("k2"), screen: s1.id });
      if (!(await waitFor(async () => (await screens()).screens.find((x) => x.id === s1.id)?.follows === false, 5000))) return [...v, "VIRTUAL-1 never got its own — proved nothing"];
      await saveBar(s1.id, ["k2", "k3", "k4"], "Desk"); await sleep(300);
      const lone = (list, ms = 5000) => waitFor(async () => { const b = await bar(); return b.of === null && b.list === list ? b : null; }, ms);
      try {
        await unplug("VIRTUAL-2");
        const b = await lone("k2 k3 k4");
        if (!b) return [...v, `VIRTUAL-1 left alone with its own: the bar shows ${J(await bar())} (want its k2 k3 k4, no chip)`];
        if (b.playing !== "k2") v.push(`VIRTUAL-1 left alone: ${J(b.playing)} is marked (want k2)`);
        if (!/^3 wallpapers, every 10m → k2 • Vol /.test(b.line ?? "") || b.lineTip) v.push(`VIRTUAL-1 left alone: the line says ${J(b.line)}, tooltip ${J(b.lineTip)}`);
        await js(drop("k4")); await http("POST", `/screens/${s1.id}`, { follow: true }); // on All again, the edit just made
        if (!(await lone("k1 k2 k3"))) v.push(`back on All: the bar shows ${J(await bar())} (want All's)`);
        await sleep(600);
        if ((await savedBar(s1.id)).list !== "k2 k3" || (await savedBar("all")).list !== "k1 k2 k3") v.push(`k4 taken off its bar: its own ${(await savedBar(s1.id)).list}, All's ${(await savedBar("all")).list} (want k2 k3 and k1 k2 k3)`);
      } finally { await plug("VIRTUAL-2"); }
      return v;
    });

    await cell("screens:bar:unplugged", async () => {
      const v = [], { s2 } = await bars(["k2", "k3", "k4"]);
      try {
        await plug("VIRTUAL-3");
        if (!(await waitFor(async () => (await screens()).screens.filter((x) => x.connected).length === 3, 5000))) return ["no third screen — proved nothing"];
        await pick(s2.id);
        if (!(await barIs(s2.id, "k2 k3 k4"))) return [`${s2.name}'s bar shows ${J(await bar())} — proved nothing`];
        // an edit, then its screen goes, All's list held back: the old bar stays, and an edit made meanwhile is still its own
        await js(HOLD(`!post && url.endsWith("/playlist/state")`));
        await js(`${drop("k4")} return true`); await unplug("VIRTUAL-2");
        if (!(await waitFor(() => js(`return window.__held.length`), 5000))) return [...v, "the unplug read no bar — proved nothing"];
        const m = await bar(); if (m.list !== "k2 k3") v.push(`until All's list is here: ${J(m)} (want k2 k3)`);
        await js(`${drop("k3")} return true`); await sleep(60);
        await js(`window.__free(); return true`);
        if (!(await barIs("all", "k1 k2 k3"))) v.push(`unplugged: the bar shows ${J(await bar())} (want All's)`);
        await sleep(600);
        if ((await savedBar(s2.id)).list !== "k2" || (await savedBar("all")).list !== "k1 k2 k3") v.push(`its bar ${(await savedBar(s2.id)).list}, All's ${(await savedBar("all")).list} (want k2 and k1 k2 k3)`);
        // plugged back it is selected again, and an edit made on All just before is All's
        await js(`${drop("k3")} return true`); await plug("VIRTUAL-2");
        if (!(await barIs(s2.id, "k2", 5000))) v.push(`plugged back: the bar shows ${J(await bar())} (want its own k2)`);
        await sleep(600);
        if ((await savedBar(s2.id)).list !== "k2" || (await savedBar("all")).list !== "k1 k2") v.push(`plugged back: its bar ${(await savedBar(s2.id)).list}, All's ${(await savedBar("all")).list} (want k2 and k1 k2)`);
      } finally { await js(`window.__free?.(); return true`); await unplug("VIRTUAL-3").catch(() => {}); await plug("VIRTUAL-2"); }
      return v;
    });

    await cell("screens:status:perScreen", async () => {
      const v = [], { s1, s2 } = await bars();
      const says = (t) => waitFor(async () => { const b = await bar(); return b.line === t ? b : null; }, 8000, 100);
      const marked = async (want, when) => { const now = async () => J([await playing(), (await bar()).playing]), w = J([want ? [want] : [], want]);
        if (!(await waitFor(async () => (await now()) === w, 3000))) v.push(`${when}: All marks ${await now()} (card, tile; want ${w})`); };
      const stop = "document.querySelector('.topbar .glow-stop:not(.out)')";
      const a = await says("All · k1");
      if (!a) return [`every screen follows All: the line says ${J((await bar()).line)} (want "All · k1")`];
      const seen = [a];
      for (const [scr, t, want] of [[s2, "k3", `${s1.name} · k1 · ${s2.name} · k3`], [s1, "k2", `${s1.name} · k2 · ${s2.name} · k3`]]) {
        await http("POST", "/apply", { path: pathOf(t), screen: scr.id });
        const b = await says(want);
        if (!b) return [...v, `${t} on ${scr.name}: the line says ${J((await bar()).line)} (want ${J(want)})`];
        if (b.lineTip !== want) v.push(`its tooltip is ${J(b.lineTip)} (want the whole line)`);
        seen.push(b);
        if (scr === s2) await marked("k1", "one screen on its own");
      }
      await marked("", "every screen on its own");
      await shot("status-per-screen", 900);
      if (!(await js(`return !!${stop}`))) v.push("every screen on its own: no Stop, though both play");
      else { await clickAt(stop); if (!(await waitFor(() => js(`return !${stop}`), 5000))) v.push("Stop is still there after it was pressed"); }
      await http("POST", "/apply", { path: pathOf("k1") });
      const e = await says("All · k1");
      await marked("k1", "applied on All");
      if (!e) v.push(`applied on All: the line says ${J((await bar()).line)} (want "All · k1")`); else seen.push(e);
      for (const b of seen) if (b.xs !== a.xs || b.h !== a.h) v.push(`it says ${J(b.line)}: the head's controls ${a.xs} → ${b.xs}, height ${a.h} → ${b.h}`);
      return v;
    });

    await cell("screens:bar:look", async () => {
      const v = [];
      // per frame through a switch: each name's opacity and how far it is from its place, the head's controls
      const FR = `const out = [], xs = new Set(), t0 = performance.now(), home = document.querySelector(".pl-target .xfade").getBoundingClientRect().y; ${turn("Previous screen")}
        await new Promise((res) => { const f = () => { const t = performance.now() - t0;
          for (const e of document.querySelectorAll(".pl-target .xfade > *")) out.push([e.dataset.nameOf, +(+getComputedStyle(e).opacity).toFixed(3), +(e.getBoundingClientRect().y - home).toFixed(1)]);
          xs.add([...document.querySelectorAll(".playlist-bar-head > :not(.pl-tip-slot)")].map((e) => Math.round(e.getBoundingClientRect().x * 2) / 2).join()); if (t < 900) requestAnimationFrame(f); else res(); }; requestAnimationFrame(f); });
        return { out, still: xs.size === 1 };`;
      try {
        for (const motion of [true, false]) {
          await http("POST", "/settings", { morphs: motion, glows: motion, liveWallpaperBehindAllTabs: !motion });
          const { s2 } = await bars(["k2", "k3"]), M = motion ? "motion on" : "motion off";
          const pic = async (n) => { const b = await js(`const r = document.querySelector(".playlist-bar").getBoundingClientRect(); return { x: Math.max(0, Math.round(r.x)), y: Math.round(r.y), width: Math.round(r.width), height: Math.round(r.height) }`);
            fs.writeFileSync(path.join(OUT, `screens-bar-look-${motion ? "on" : "off"}-${n}.png`), (await win.webContents.capturePage(b)).toPNG()); };
          await pic("before");
          const run = js(FR); await sleep(motion ? 110 : 60); await pic("mid"); const r = await run; await pic("after");
          for (const k of ["all", s2.id]) {
            const f = r.out.filter((x) => x[0] === k), far = Math.max(...f.map((x) => (x[1] > 0.05 ? Math.abs(x[2]) : 0)));
            if (!f.some((x) => x[1] > 0.05 && x[1] < 0.95)) v.push(`${M}: ${k === "all" ? "the old" : "the new"} name never fades`);
            if (motion && far < 1) v.push(`${M}: ${k === "all" ? "the old" : "the new"} name doesn't roll (${far} px)`);
            if (!motion && far > 0.5) v.push(`${M}: ${k === "all" ? "the old" : "the new"} name moved ${far} px`);
          }
          if (!r.still) v.push(`${M}: the switch moved the head's controls`);
          const b = await bar();
          if (b.chip !== s2.name) v.push(`${M}: it comes to rest on ${J(b.chip)} (want ${s2.name})`);
          const l = await js(`const c = document.querySelector(".pl-target"), n = c.querySelector(".xfade > :not([data-off]) > .pl-target-name"); return { ring: getComputedStyle(c).boxShadow, name: getComputedStyle(n).filter, bg: getComputedStyle(c).backgroundColor }`);
          if (l.ring === "none") v.push(`${M}: a screen's own list isn't ringed`);
          if (!motion && !/drop-shadow/.test(l.name)) v.push(`bg-live: the name has no shadow (${l.name})`);
        }
      } finally { await http("POST", "/settings", { morphs: true, glows: true, liveWallpaperBehindAllTabs: false }); }
      return v;
    });

    // per frame through a step: each face's opacity, how far it is from its place, its key; the bar's controls' left edges
    const STEP = (label) => `const out = [], xs = new Set(), t0 = performance.now();
      document.querySelector('.screen-car [aria-label="${label}"]').click();
      await new Promise((res) => { const f = () => { const t = Math.round(performance.now() - t0);
        const home = document.querySelector(".screen-car-faces").getBoundingClientRect().x;
        out.push([t, ...[...document.querySelectorAll(".screen-car-face")].map((e) => [e.dataset.face, e.classList.contains("out"), +(+getComputedStyle(e).opacity).toFixed(3), +(e.getBoundingClientRect().x - home).toFixed(1)])]);
        xs.add([...document.querySelectorAll(".topbar > *, .screen-car > *")].map((e) => Math.round(e.getBoundingClientRect().x * 2) / 2).join());
        if (t < 500) requestAnimationFrame(f); else res(); }; requestAnimationFrame(f); });
      return { fr: out, still: xs.size === 1 };`;
    await cell("screens:car:look", async () => {
      const v = [];
      for (const motion of [true, false]) {
        await http("POST", "/settings", { morphs: motion, glows: motion, liveWallpaperBehindAllTabs: !motion });
        await fresh(); const M = motion ? "motion on" : "motion off";
        send({ type: "mouseMove", x: 5, y: 400 });
        for (const [label, dir] of [["Next screen", 1], ["Previous screen", -1]]) {
          const run = js(STEP(label)); await sleep(motion ? 90 : 45); await shot(`car-${motion ? "on" : "off"}-${dir > 0 ? "next" : "prev"}-mid`);
          const r = await run;
          const faces = { in: r.fr.flatMap((f) => f.slice(1).filter((x) => !x[1])), out: r.fr.flatMap((f) => f.slice(1).filter((x) => x[1])) };
          for (const k of ["in", "out"]) {
            if (!faces[k].some((x) => x[2] > 0.05 && x[2] < 0.95)) v.push(`${M}, ${label}: the face going ${k} never fades (${J(faces[k].slice(0, 6))})`);
            const far = faces[k].reduce((a, x) => (Math.abs(x[3]) > Math.abs(a) ? x[3] : a), 0), want = (k === "in" ? 1 : -1) * dir;
            if (motion && !(Math.sign(far) === want && Math.abs(far) > 3 && Math.abs(far) <= 12.5)) v.push(`${M}, ${label}: the face going ${k} slides ${far} px (want towards ${want * 12})`);
            if (!motion && Math.abs(far) > 0.5) v.push(`${M}, ${label}: the face going ${k} moved ${far} px`);
          }
          const end = r.fr.at(-1).slice(1);
          if (end.length !== 1 || end[0][2] < 0.99 || Math.abs(end[0][3]) > 0.5) v.push(`${M}, ${label}: it doesn't come to rest on one face (${J(end)})`);
          if (!r.still) v.push(`${M}, ${label}: the step moved something else in the bar`);
        }
        await shot(`car-${motion ? "on" : "off-bglive"}`);
        const l = await js(`const d = document.querySelector(".screen-car-dots > i[data-on]"), n = document.querySelector(".screen-car-name"); return { dot: getComputedStyle(d).boxShadow, name: getComputedStyle(n).filter }`);
        if (motion && l.dot === "none") v.push("the selected dot has no glow");
        if (!motion && l.dot !== "none") v.push(`no-glow: the selected dot still glows (${l.dot})`);
        if (!motion && !/drop-shadow/.test(l.name)) v.push(`bg-live: the name has no shadow (${l.name})`);
      }
      await http("POST", "/settings", { morphs: true, glows: true, liveWallpaperBehindAllTabs: false });
      return v;
    });

    for (const w of [1360, 1200, 1000, 880, 761]) await cell(`screens:car:room:${w}`, async () => {
      const v = []; await fresh();
      const gone = (await http("GET", "/library")).json.find((i) => i.title === "k4");
      await http("POST", "/library/trash", { items: [gone] });
      try {
        win.setContentSize(w, 700); await load();
        for (const pg of ["Library", "Browse", "Settings"]) {
          await js(`[...document.querySelectorAll(".tab")].find((t) => t.textContent.trim() === ${J(pg)}).click(); return true`); await sleep(900);
          if (pg === "Browse") { const ws = (await http("GET", "/sources")).json.find((x) => x.supportsTagFilter)?.name;
            await js(`[...document.querySelectorAll(".pill")].find((p) => p.textContent.trim() === ${J(ws)})?.click(); return true`); await sleep(600); }
          const r = await js(`const tb = document.querySelector(".topbar"), sb = tb.querySelector(".pill-strip")?.getBoundingClientRect();
            const parts = [...tb.querySelectorAll(".tab, .pill, .level-pills, .mini:not(.screen-car-arrow), .screen-car, .tsearch, .btn, [data-sortsplit]")].map((e) => { let b = e.getBoundingClientRect();
              if (sb && e.closest(".pill-strip")) { const x = Math.max(b.left, sb.left + 10), q = Math.min(b.right, sb.right - 10); if (q - x <= 1) return null; b = new DOMRect(x, b.top, q - x, b.height); }
              return b.width > 0 && !e.parentElement.closest("[data-sortsplit], .tsearch") ? { k: (e.getAttribute("aria-label") ?? e.textContent.trim()).slice(0, 16) || e.className, x: b.left, r: b.right, y: b.top, m: b.top + b.height / 2 } : null; }).filter(Boolean).sort((a, b) => a.x - b.x);
            return { parts, W: innerWidth, h: tb.getBoundingClientRect().height, over: tb.scrollWidth - tb.clientWidth, has: { undo: !!tb.querySelector("[aria-label=Undo]"), stop: !!tb.querySelector("[aria-label^=Stop]"), car: !!tb.querySelector(".screen-car-chip") },
              strip: sb ? Math.round(sb.width) : null, field: Math.round(tb.querySelector(".tsearch")?.getBoundingClientRect().width ?? 0), chip: Math.round(tb.querySelector(".screen-car")?.getBoundingClientRect().width ?? 0) }`);
          console.log(`        ${pg} ${r.W}: carousel ${r.chip}, field ${r.field}, strip ${r.strip}, overflow ${r.over}`);
          if (!r.has.undo || !r.has.stop || !r.has.car) { v.push(`${pg}: ${J(r.has)} — not the fullest bar, proved nothing`); continue; }
          const ms = r.parts.map((p) => p.m);
          if (Math.max(...ms) - Math.min(...ms) > 4) v.push(`${pg}: the bar wraps (${J(r.parts.map((p) => [p.k, Math.round(p.m)]))})`);
          if (r.over > 0 || r.parts.at(-1).r > r.W + 0.5) v.push(`${pg}: the bar runs out of the window by ${Math.max(r.over, Math.round(r.parts.at(-1).r - r.W))} px`);
          for (let i = 1; i < r.parts.length; i++) if (r.parts[i].x < r.parts[i - 1].r - 0.5) v.push(`${pg}: "${r.parts[i].k}" lies over "${r.parts[i - 1].k}" by ${(r.parts[i - 1].r - r.parts[i].x).toFixed(1)} px`);
          await shot(`room-${pg.toLowerCase()}-${w}`);
        }
      } finally { await http("POST", "/library/undo"); win.setContentSize(1400, 900); }
      return v;
    });
  } catch (e) {
    results.push({ name: "setup", v: [e.message] });
    console.log(`ERROR setup: ${e.message}`);
  }
  const fail = results.filter((r) => r.v.length).length;
  console.log(`SCREENS pass=${results.length - fail} fail=${fail}`);
  fs.writeFileSync(path.join(OUT, "screens.json"), J(results, null, 1));
  app.exit(fail ? 1 : 0);
});
