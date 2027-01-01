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
//   screens:status:loopOwn    toggle-loop-current on a screen's own playlist marks that screen's part of the line and its item's
//                          sidebar, never All's: after a reload, with one screen left, until it is let go or something else plays there
//   screens:status:loopAll    the same on All while a screen has its own playlist: All's is marked, never that screen's
//   screens:status:loopEnds   a hold that ends outside the page (the tray's, switcher's and commands' own requests: an apply of the same
//                          picture on the screen that holds, a Play there, one that switches nothing, a Play on All) leaves the line
//                          and the sidebar, that place's alone; a Next or a playlist edit the hold outlives keeps it; an answer from
//                          before the end that comes after it doesn't bring it back
//   screens:status:readFails  the page's first read of the screens refused: the one it makes when its socket is open shows them
//   screens:status:stopFails  Stop with the backend not answering says so on the line; the button stays, the wallpaper plays on
//   screens:pop:open       the chip opens its screen's settings under it, focus in them, Tab going round inside, no key reaching the
//                          carousel; Escape closes an open list first, then them (focus back on the chip); a click beside closes them
//                          and nothing else
//   screens:pop:focusLost  Global pressed takes its button, and the focus, away: Delete doesn't reach the cards selected behind the
//                          settings, Tab goes back into them, Escape closes them
//   screens:pop:rename     Enter saves the name, the carousel follows; Escape puts it back, an empty one isn't saved
//   screens:pop:volume     a drag is heard at once on that screen alone and saved once it rests; Global goes back; the chip mutes that
//                          screen alone
//   screens:pop:saveAfterClose  a volume and a cap set, then another screen's settings opened before they are saved: both land on the
//                          screen they were made on
//   screens:pop:lateFailure  a name refused after the click beside the settings that saved it: said on the Library's line; one refused
//                          while they are open: in them alone
//   screens:pop:follower   a follower's volume, speed and cap rest with the reason; its own wallpaper while they are open wakes them, no
//                          row moving; back on All with a value unsaved: resting, nothing sent, no error
//   screens:pop:followAll  Playlist's Follow All: that screen shows All's source again, the other unchanged
//   screens:pop:playlist   a saved name plays there alone, also when the selection moves on; "Its own playlist" plays its own again
//   screens:pop:lateList   Follow All chosen while the playlist chosen just before is still being read: it follows All, nothing plays there;
//                          Stop pressed instead: nothing plays
//   screens:pop:scenes     scenes off: every scene card dimmed with that screen's name, for it and for All, none for the other; a click
//                          on one says why on the status line and sends nothing. screens-pop-scenes.png
//   screens:pop:sceneFps   Scene frame rate on a follower: there while scenes play (Play scenes), the global's until set; a value is
//                          saved and on that output alone, no row moving; the global changed: only the other screen's; Global and 0;
//                          resting, saying why, with scenes off on that screen; its own wallpaper keeps it
//   screens:pop:dontUse    the output goes empty, the settings stay; the last screen in use can't go, and brings the other back
//   screens:pop:unplugged  the screen unplugged while they are open: they close, nothing is saved elsewhere, no error; plugged back
//                          they stay closed
//   screens:pop:onlyUnused every screen in use unplugged, two unused left: the first one's chip alone, with its picture, the selection
//                          still All, a card's click shown there as All's; the other listed with "Use it"; its own box unticks: in
//                          use again. screens-pop-only-unused.png
//   screens:pop:single     one screen: name, fit and scenes, no word of All; Fit reaches the player; with Play scenes on its scene
//                          frame rate too, live and the player's at once, resting greyed with the reason while it plays no scenes
//   screens:pop:look       they drop in; every row's edges and height line up; bg-live: the fill translucent; a small window: inside
//                          it, scrolling. screens-pop-*.png
//   screens:all:followers  All's settings list who follows and who has its own, and Follow All from there
//   screens:all:reach      "Keybinds act on" the screen picked here: a Random with no screen named acts on it alone
//   screens:all:focused    "The focused screen" is offered only where the compositor says which one that is (a stand-in for Hyprland's
//                          socket), a choice made before stays shown; a Random then acts on that screen alone. screens-all-focused.png
//   screens:all:sound      "Sound from": the list's entries, those under All screens dimmed, the one that acts "heard now"; one up by
//                          keys: heard, saved, the silent screen's Volume says so
//   screens:all:soundDrag:<on|off> a screen dragged to the top: heard and saved, the others gliding aside (motion off: at once)
//   screens:all:soundGone  an unplugged screen's entry stays, dimmed, until it is back; a rename shows at once
//   screens:map:drag       a tile dropped on the other's far side lies flush there, one save, no tile resized, the carousel in that
//                          order; Escape in a drag gives it up
//   screens:map:keys       the arrow keys walk the focused tile round the other, always touching it
//   screens:map:scaled     a screen at scale 1.5 is drawn as large as it is on the desktop, beside an unscaled one and one turned
//                          upright, each flush against the next; the carousel's All too. screens-map-scaled.png
//   screens:span:shown     All's settings offer "Show as one picture across the screens", off, its fit resting until it is on; one
//                          screen's settings and a lone screen's don't
//   screens:span:draws     ticked: each output draws its part of the picture that was whole on both, the same source playing on;
//                          the arrow keys take a screen to the other side: the parts swap; Stretch and closing at once: saved
//   screens:span:leaves    a screen given its own wallpaper: both whole; its Fit rests while it shows a part, saying why, and wakes;
//                          Follow All: the parts again; unticked: both whole
//   screens:span:sceneFps  a screen with a scene frame rate of its own in the one picture: both outputs at the global's, its row
//                          resting on that, saying why; unticked: its own again, live
//   screens:span:look      ticked and unticked, the tiles' pictures cross-fade to their parts and back, motion on and off; the parts
//                          make one picture on the map and the carousel. screens-span-*.png
//   screens:item:values    a wallpaper playing on All and on VIRTUAL-2 as its own, its sidebar: "Set per screen" changes nothing
//                          heard; a value set on one screen plays and is saved there alone; the picker's move sends nothing; a reset
//                          goes back to what it inherits, named; saved over a reload; it opens on the carousel's screen; an
//                          unplugged one with values stays
//   screens:item:reset     a volume and a speed the same everywhere reset straight after a drag: a screen with its own plays at its own
//   screens:item:undo      "Same everywhere" straight after a drag: All's value everywhere, no dialog, Undo brings the rest back
//   screens:item:props     a scene's properties the same way; the section stays put while the picker moves
//   screens:item:motion    the picker's row fades in and out and what is below glides (motion off: takes its place at once); 1400 and 800 px,
//                          glow, motion and the live background each on and off: nothing cut. screens-item-*.png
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
const net = require("net");
const { ctlClient } = require("./player-ctl");

const E = process.env;
const U = E.LIASCAPE_URL;
const { withToken, authHeaders } = require("./api-auth"); // the backend's API token (.claude/rules/backend/api.md § Security)
const OUT = E.LIASCAPE_OUT;
const K = JSON.parse(E.LIASCAPE_CLIPS); // library videoPaths of k1..k4
const ONLY = require("./cell-filter")(E); // --only, and on a parallel stack its share of the cells (cell-filter.js)
const { listing } = require("./cell-list");
const BS = require("./browse-source"); // only(name): Browse shows that source alone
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
      await js(`return await ${BS.only(J(name))}`);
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

    // toggle-loop-current holds one rotation: All's, or a screen's own. `own`: which of the two is held here, the first screen
    // playing [k2 k3] of its own and the other All's [k1 k2 k3]. The words on the line, then each screen's part of it and the
    // sidebar's chip on what the selected screen plays: at once, after a reload, with one screen left, and after it is let go
    const loopCell = (own) => async () => {
      const v = [], { s1, s2 } = await bars(), LOOP = ", looping this one (toggle-loop-current)";
      const line = async () => (await bar()).line, words = () => js(`return document.querySelector(".playlist-bar-head [data-st=status]:not(.out)")?.textContent ?? null`);
      const loop = async () => (await http("POST", "/action", { name: "toggle-loop-current", screen: own ? s1.name : "all" })).status;
      const two = (held) => `${s1.name} · k2${held && own ? LOOP : ""} · ${s2.name} · k1${held && !own ? LOOP : ""}`;
      const lineIs = async (want, when) => { if (!(await waitFor(async () => (await line()) === want, 9000, 100))) v.push(`${when}: the line says ${J(await line())} (want ${J(want)})`); };
      // the sidebar on `t`, opened if it isn't: whether it says it loops
      const chip = async (t) => {
        const title = () => js(`return document.querySelector(".side-panel:not(.closing) .side-head h2")?.textContent.trim() ?? null`);
        if ((await title()) !== t) await js(`const e = ${cardSel(t)}, r = e.getBoundingClientRect(); e.dispatchEvent(new MouseEvent("contextmenu", { bubbles: true, cancelable: true, button: 2, clientX: r.x + r.width / 2, clientY: r.y + r.height / 2 }));`);
        if (!(await waitFor(async () => (await title()) === t, 3000, 50))) throw new Error(`no sidebar on ${t}: ${J(await title())}`);
        await sleep(300);
        return js(`return !!document.querySelector(".side-panel:not(.closing) [data-side-looping]")`);
      };
      const chipIs = async (id, t, want, when) => { await pick(id); const c = await chip(t); if (c !== want) v.push(`${when}: ${t}'s sidebar ${c ? "says it loops" : "doesn't say it loops"}`); };
      const chips = async (held, when) => { await chipIs(s1.id, "k2", held && own, `${when}, ${s1.name} selected`); await chipIs("all", "k1", held && !own, `${when}, All selected`); };
      const a = await http("POST", "/playlist/play", { paths: ["k1", "k2", "k3"].map(pathOf) }); await settled();
      const p = await http("POST", "/playlist/play", { paths: ["k2", "k3"].map(pathOf), screen: s1.id });
      if (a.status !== 200 || p.status !== 200 || !(await waitFor(async () => (await line()) === two(false), 9000, 100))) return [`the two playlists: ${a.status} ${p.status}, the line says ${J(await line())} (want ${J(two(false))}): proved nothing`];
      let held = false;
      try {
        const st = await loop(); if (st !== 200) return [`toggle-loop-current: ${st}`];
        held = true;
        if (!(await waitFor(async () => /^Looping /.test((await words()) ?? ""), 4000, 50))) return [`the page never said it loops (${J(await words())}): proved nothing`];
        await lineIs(two(true), "held");
        await chips(true, "held");
        await shot(`status-loop-${own ? "own" : "all"}`, 900);
        await load();
        await lineIs(two(true), "after a reload");
        await chips(true, "after a reload");
        await unplug("VIRTUAL-2");
        if (!(await waitFor(async () => (await car())?.n === 1, 5000))) return [...v, `one screen left: still ${J(await car())}`];
        const one = await waitFor(async () => { const l = await line(); return l && /k2/.test(l) && !l.includes(" · k1") ? l : null; }, 5000, 100);
        if (!one || one.includes(LOOP) !== own) v.push(`one screen left: the line says ${J(one ?? await line())} (want it ${own ? "" : "not "}looping)`);
        if ((await chip("k2")) !== own) v.push(`one screen left: k2's sidebar ${own ? "doesn't say" : "says"} it loops`);
        await plug("VIRTUAL-2");
        if (!(await waitFor(async () => (await car())?.n === 3, 5000))) return [...v, `plugged back: ${J(await car())}`];
        await lineIs(two(true), "plugged back");
        await loop(); held = false;
        await lineIs(two(false), "let go");
        await chips(false, "let go");
        // a Play where it is held ends it (PlayerProgram.LoadNow)
        await loop(); held = true; await lineIs(two(true), "held again");
        await pick(own ? s1.id : "all");
        await clickAt(cardSel("k4"));
        await lineIs(own ? `${s1.name} · k4 · ${s2.name} · k1` : "All · k4", "k4 applied there");
        held = false;
      } finally { await plug("VIRTUAL-2"); if (held) await loop(); await http("POST", "/apply", { path: pathOf("k1") }); }
      return v;
    };
    await cell("screens:status:loopOwn", loopCell(true));
    await cell("screens:status:loopAll", loopCell(false));

    await cell("screens:status:loopEnds", async () => {
      const v = [], { s1, s2 } = await bars(), LOOP = ", looping this one (toggle-loop-current)";
      const ALL = ["k1", "k2", "k3"], OWN = ["k2", "k3"], play = (titles, screen, playlistStart = "start_over") => http("POST", "/playlist/play", { paths: titles.map(pathOf), settings: { ...PS, playlistStart }, ...(screen ? { screen } : {}) });
      const loop = (screen) => http("POST", "/action", { name: "toggle-loop-current", screen });
      const keeps = async (of) => (await ctl.call("get", { path: `prog:${of === "all" ? "main" : of}.keep` }).catch(() => ({ value: null }))).value === true;
      const line = async () => (await bar()).line;
      // `own` / `all`: what loops on s1, which plays k<a>, and on All, which plays k1. The player says the same, or the step proved nothing
      const says = async (a, own, all, when) => {
        const want = `${s1.name} · ${a}${own ? LOOP : ""} · ${s2.name} · k1${all ? LOOP : ""}`;
        if (!(await waitFor(async () => (await keeps(s1.id)) === own && (await keeps("all")) === all, 9000, 50))) throw new Error(`${when}: the player holds own ${await keeps(s1.id)}, All ${await keeps("all")} (want ${own}, ${all}) — proved nothing`);
        if (!(await waitFor(async () => (await line()) === want, 7000, 50))) v.push(`${when}: the line says ${J(await line())} (want ${J(want)})`);
      };
      // a request made before the hold's end, answered after it
      const ses = win.webContents.session.webRequest, held = [];
      try {
        await play(ALL); await settled(); await play(OWN, s1.id);
        await says("k2", false, false, "two playlists");
        await loop(s1.name); await loop("all");
        await says("k2", true, true, "both held");
        await pick(s1.id);
        await js(`const e = ${cardSel("k2")}, r = e.getBoundingClientRect(); e.dispatchEvent(new MouseEvent("contextmenu", { bubbles: true, cancelable: true, button: 2, clientX: r.x + r.width / 2, clientY: r.y + r.height / 2 }));`);
        const chip = () => js(`return !!document.querySelector(".side-panel:not(.closing) [data-side-looping]")`);
        if (!(await waitFor(chip, 4000, 50))) v.push("held: k2's sidebar doesn't say it loops");
        await http("POST", "/apply", { path: pathOf("k2"), screen: s1.id });
        await says("k2", false, true, `k2 applied on ${s1.name}`);
        if (!(await waitFor(async () => !(await chip()), 3000, 50))) v.push(`k2 applied on ${s1.name}: its sidebar still says it loops`);
        await play(OWN, s1.id); await loop(s1.name);
        await says("k2", true, true, "its playlist again, held");
        await settled(); const src = (await shown())["VIRTUAL-1"].src;
        await play(OWN, s1.id, "resume");
        await says("k2", false, true, "the playlist that plays, played again");
        if ((await shown())["VIRTUAL-1"].src !== src) v.push("the Play that resumes what plays switched: proved nothing of one that doesn't");
        await loop(s1.name); await says("k2", true, true, "held again");
        await http("POST", "/next", { screen: s1.id });
        await says("k3", true, true, "Next on a held playlist");
        await saveBar("all", ["k1", "k3", "k4"]);
        await says("k3", true, true, "All's playlist edited");
        let n = 0, go; const out = new Promise((r) => (go = r));
        ses.onHeadersReceived({ urls: [`${U}/screens*`, `${U}/current*`] }, (d, cb) => { if (d.method !== "GET") return cb({}); held.push(d.url); n++; out.then(() => cb({})); });
        try {
          const loading = load();
          if (!(await waitFor(() => held.some((u) => /screens/.test(u)) && held.some((u) => /current/.test(u)), 8000, 20))) v.push("the page's first reads never came: proved nothing");
          await sleep(600); // its socket is open
          await http("POST", "/apply", { path: pathOf("k3"), screen: s1.id });
          if (!(await waitFor(async () => !(await keeps(s1.id)), 5000, 50))) v.push("the apply didn't end the hold: proved nothing");
          await settled(); go(); await loading;
        } finally { go(); ses.onHeadersReceived(null); }
        await says("k3", false, true, `an answer from before ${s1.name}'s hold ended, after it`);
        await play(ALL);
        if (!(await waitFor(async () => (await line()) === "All · k1", 7000, 50))) v.push(`played on All: the line says ${J(await line())} (want "All · k1")`);
      } finally { await http("POST", "/apply", { path: pathOf("k1") }); }
      return v;
    });

    await cell("screens:status:readFails", async () => {
      const v = [], { s1, s2 } = await bars(["k2"]), want = `${s1.name} · k1 · ${s2.name} · k2`;
      const ses = win.webContents.session.webRequest; let n = 0;
      ses.onBeforeRequest({ urls: [`${U}/screens*`] }, (d, cb) => cb({ cancel: d.method === "GET" && n++ === 0 }));
      try { await load(); } finally { ses.onBeforeRequest(null); }
      if (!(await waitFor(async () => (await bar()).line === want, 7000, 50))) v.push(`the line says ${J((await bar()).line)} (want ${J(want)})`);
      if (!(await car())) v.push("no screens to turn through");
      if (n < 2) v.push(`the page read the screens ${n} time(s): proved nothing`);
      return v;
    });

    await cell("screens:status:stopFails", async () => {
      const v = []; await bars();
      await js(`const f = window.fetch; window.fetch = (u, o) => { if (new URL(String(u), location.href).pathname !== "/stop") return f(u, o); window.fetch = f; return Promise.reject(new TypeError("Failed to fetch")); }; return true`);
      await clickAt(`document.querySelector(".topbar .glow-stop:not(.out)")`);
      const want = "Couldn't stop: Liascape's backend isn't answering";
      const says = () => js(`return document.querySelector(".playlist-bar-head .status .st-layer:not(.out)")?.textContent ?? null`); // a message, not bar()'s now-playing line
      if (!(await waitFor(async () => (await says()) === want, 2000))) v.push(`the line says ${J(await says())} (want ${J(want)})`);
      if (!(await js(`return !!document.querySelector(".topbar .glow-stop:not(.out)")`))) v.push("Stop went, though nothing was stopped");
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

    // ---- the settings behind the chip (ScreenPopover.tsx) ----
    const POP = `.screen-pop:not(.closing)`, ROW = (r) => `document.querySelector('${POP} [data-side-row="${r}"]')`;
    const popAt = () => js(`return document.querySelector(${J(POP)})?.dataset.screenPop ?? null`);
    const rowsOf = () => js(`return [...document.querySelectorAll(${J(POP + " [data-side-row]")})].map((r) => r.dataset.sideRow)`);
    const rowIs = (r) => js(`const e = ${ROW(r)}; if (!e) return null; const i = e.querySelector("input"); return { off: e.classList.contains("disabled"), why: e.title, value: i?.type === "checkbox" ? i.checked : i?.value ?? null, dis: i?.disabled ?? null, own: !e.querySelector(".side-global") }`);
    const openPop = async (id) => { await pick(id); await clickAt(`document.querySelector(".screen-car-chip")`);
      if (!(await waitFor(async () => (await popAt()) === id, 2000))) throw new Error(`the chip opened ${J(await popAt())}, want ${id}'s settings`); await sleep(350); };
    // a click on the clear backdrop, off the popover and the bar
    const closePop = async () => { const p = { x: 12, y: 500 }; send({ type: "mouseMove", ...p }); send({ type: "mouseDown", ...p, button: "left", clickCount: 1 }); send({ type: "mouseUp", ...p, button: "left", clickCount: 1 }); await sleep(350); };
    const setup = async (id) => (await screens()).screens.find((s) => s.id === id);
    const setIn = (r, val) => js(`const i = ${ROW(r)}.querySelector("input"); Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value").set.call(i, ${J(String(val))}); i.dispatchEvent(new Event("input", { bubbles: true })); return true`);
    const dB = (pct) => 60 * Math.log10(pct / 100);
    const gain = async (name) => { const src = (await shown())[name].src; return src ? (await ctl.call("get", { path: `${src}.gain.user` })).value : null; };
    const gainIs = (name, pct, ms = 3000) => waitFor(async () => { const g = await gain(name); return g != null && Math.abs(g - dB(pct)) < 0.05; }, ms);
    // the page's own saves of a screen, in order: [id, body]
    const spy = () => js(`if (!window.__saves) { window.__saves = []; const f = window.fetch; window.fetch = (u, o) => { const p = new URL(String(u), location.href).pathname; if (o?.method === "POST" && /^\\/(screens|preview|apply)/.test(p)) window.__saves.push([p, JSON.parse(o.body ?? "{}")]); return f(u, o); }; } window.__saves.length = 0; return true`);
    const saves = (re = /^\/screens\/(?!picked)/) => js(`return window.__saves`).then((s) => s.filter((x) => re.test(x[0])));
    // both screens on k1, VIRTUAL-2 on its own k2 if asked; every screen's settings as a new screen's
    const two = async (own = false) => {
      for (const s of (await screens()).screens) await http("POST", `/screens/${s.id}`, { name: s.connector, use: true, follow: true, fit: null, sceneFps: null, allowScenes: true, x: 0, y: 0 });
      await http("POST", "/screens/all", { keybinds: "all" });
      await http("POST", "/screens/all", { span: false, spanFit: null });
      const s1 = await idOf("VIRTUAL-1"), s2 = await idOf("VIRTUAL-2");
      await http("POST", "/screens/all", { soundFrom: ["all", s1, s2, "loudest"] });
      // side by side, over any screen an earlier cell added and unplugged: beside them it would shrink the arrangement
      await http("POST", `/screens/${s2}`, { x: 640, y: 0 });
      await fresh("k1");
      if (own) { await http("POST", "/apply", { path: pathOf("k2"), screen: s2 });
        if (!(await waitFor(async () => { const s = await shown(); return !s.switching && base(s["VIRTUAL-2"].path) === base(pathOf("k2")) && !(await setup(s2)).follows; }, 8000, 100))) throw new Error("VIRTUAL-2 never got its own k2"); await sleep(300); }
      await spy(); return { s1, s2 };
    };

    await cell("screens:pop:open", async () => {
      const v = []; const { s2 } = await two();
      await openPop(s2);
      const r = await js(`const p = document.querySelector(${J(POP)}), b = p.getBoundingClientRect(), c = document.querySelector(".screen-car-chip").getBoundingClientRect(); return { in: b.left >= 0 && b.right <= innerWidth && b.bottom <= innerHeight, under: b.top >= c.bottom, label: p.getAttribute("aria-label"), focus: p.contains(document.activeElement) }`);
      if (!r.in || !r.under) v.push(`it isn't under the chip and in the window (${J(r)})`);
      if (r.label !== "VIRTUAL-2 settings" || !r.focus) v.push(`dialog ${J(r)} (want "VIRTUAL-2 settings", focus in it)`);
      const seen = []; for (let i = 0; i < 14; i++) { await key("Tab"); seen.push(await js(`const a = document.activeElement; return a.closest(${J(POP)}) ? a.closest("[data-side-row]")?.dataset.sideRow : "OUT"`)); }
      if (seen.includes("OUT") || new Set(seen).size < 4) v.push(`Tab goes through ${J(seen)} (want round inside it)`);
      const sel = (await car()).sel; await key("Right"); if ((await car()).sel !== sel) v.push("an arrow key in it turned the carousel");
      await clickAt(`${ROW("playlist")}.querySelector(".sel")`); await sleep(200); await key("Escape");
      if ((await popAt()) !== s2) v.push("Escape in the open Playlist list closed the settings too");
      await key("Escape"); await sleep(250);
      if (await popAt()) v.push("Escape doesn't close it");
      if (!(await js(`return document.activeElement === document.querySelector(".screen-car-chip")`))) v.push("Escape doesn't put the focus back on the chip");
      await openPop(s2); const shows = J(await shown()); await closePop();
      if (await popAt()) v.push("a click beside it doesn't close it");
      if (J(await shown()) !== shows) v.push("that click reached the page under it");
      return v;
    });

    await cell("screens:pop:focusLost", async () => {
      const v = []; const { s2 } = await two(true);
      await http("POST", `/screens/${s2}`, { volume: 40 }); await sleep(300);
      // a delete is counted, never sent
      await js(`window.__trash = 0; const f = window.fetch; window.fetch = (u, o) => { if (new URL(String(u), location.href).pathname !== "/library/trash") return f(u, o); window.__trash++; return Promise.resolve(Response.json({ error: "not in this probe" }, { status: 500 })); }; return true`);
      await js(`document.activeElement?.blur(); return true`);
      send({ type: "keyDown", keyCode: "A", modifiers: ["control"] }); send({ type: "keyUp", keyCode: "A", modifiers: ["control"] }); await sleep(200);
      const n = await js(`return document.querySelectorAll(".lib-scroll .card.selected").length`);
      const lose = async (vol) => { if (vol) { await setIn("volume", 40); await sleep(500); } await clickAt(`${ROW("volume")}.querySelector(".mini.ico")`); await sleep(500); return js(`return document.activeElement === document.body`); };
      await openPop(s2);
      if (!n || !(await lose(false))) return [`${n} cards selected, the focus on ${await js(`return document.activeElement.tagName`)} after Global — proved nothing`];
      await key("Escape"); await sleep(250); if (await popAt()) v.push("Escape doesn't close them"); else await openPop(s2);
      if (!(await lose(true))) return [...v, "the second Global kept the focus — proved nothing"];
      await key("Tab"); if (!(await js(`return !!document.activeElement.closest(${J(POP)})`))) v.push("Tab didn't go back into the settings");
      if (!(await lose(true))) return [...v, "the third Global kept the focus — proved nothing"];
      if ((await js(`return document.querySelectorAll(".lib-scroll .card.selected").length`)) !== n) return [...v, "the cards are no longer selected — proved nothing"];
      await key("Delete"); // last: its error would take the keys after it
      if (await js(`return window.__trash`)) v.push(`Delete in the settings deleted the ${n} cards selected behind them`);
      return v;
    });

    await cell("screens:pop:rename", async () => {
      const v = []; const { s2 } = await two();
      await openPop(s2); await setIn("name", "Left"); await js(`${ROW("name")}.querySelector("input").focus(); return true`); await key("Return");
      if (!(await waitFor(async () => (await setup(s2)).name === "Left", 3000))) v.push(`saved as ${J((await setup(s2)).name)}`);
      if (!(await waitFor(async () => (await car()).name === "Left", 2000))) v.push(`the carousel says ${J((await car()).name)}`);
      await setIn("name", "Lost"); await key("Escape"); await sleep(300);
      if (!(await popAt()) || (await rowIs("name")).value !== "Left") v.push(`Escape while typing: open ${J(await popAt())}, the field ${J(await rowIs("name"))} (want the settings open, the name back)`);
      await setIn("name", "   "); await js(`${ROW("name")}.querySelector("input").blur(); return true`); await sleep(400);
      if ((await setup(s2)).name !== "Left") v.push(`an empty name was saved: ${J((await setup(s2)).name)}`);
      await http("POST", `/screens/${s2}`, { name: "VIRTUAL-2" });
      return v;
    });

    await cell("screens:pop:volume", async () => {
      const v = []; const { s2 } = await two(true);
      await openPop(s2);
      const g1 = await gain("VIRTUAL-1"), b = await js(`const r = ${ROW("volume")}.querySelector("input").getBoundingClientRect(); return { x: Math.round(r.x + r.width * .7), y: Math.round(r.y + r.height / 2), w: r.width }`);
      send({ type: "mouseMove", x: b.x, y: b.y }); send({ type: "mouseDown", x: b.x, y: b.y, button: "left", clickCount: 1 });
      for (let i = 1; i <= 10; i++) { send({ type: "mouseMove", x: Math.round(b.x - b.w * .03 * i), y: b.y, button: "left", modifiers: ["leftButtonDown"] }); await sleep(35); }
      const held = +(await rowIs("volume")).value, during = await saves();
      if (!(await gainIs("VIRTUAL-2", held, 1500))) v.push(`held at ${held}: VIRTUAL-2 plays at ${await gain("VIRTUAL-2")} dB (want ${dB(held).toFixed(2)})`);
      if ((await gain("VIRTUAL-1")) !== g1) v.push(`the drag moved VIRTUAL-1 too: ${g1} → ${await gain("VIRTUAL-1")}`);
      send({ type: "mouseUp", x: Math.round(b.x - b.w * .3), y: b.y, button: "left", clickCount: 1 });
      if (during.length > 1) v.push(`${during.length} saves while it was dragged (want none until it rests)`);
      if (!(await waitFor(async () => (await setup(s2)).volume === held, 2000))) v.push(`saved ${(await setup(s2)).volume} (want ${held})`);
      // the Global button goes back
      await clickAt(`${ROW("volume")}.querySelector(".mini.ico")`);
      if (!(await waitFor(async () => (await setup(s2)).volume === null, 2000))) v.push(`Global: saved ${(await setup(s2)).volume}`);
      const gl = (await http("GET", "/settings")).json.volume;
      if (!(await gainIs("VIRTUAL-2", gl))) v.push(`Global: VIRTUAL-2 plays at ${await gain("VIRTUAL-2")} dB (want the global ${gl})`);
      // the chip: this screen's sound only
      await clickAt(`${ROW("volume")}.querySelector(".side-mute")`);
      if (!(await waitFor(async () => (await setup(s2)).muted === true, 2000))) v.push("the mute chip doesn't mute the screen");
      if ((await http("GET", "/settings")).json.noAudio) v.push("the mute chip muted everything");
      await clickAt(`${ROW("volume")}.querySelector(".side-mute")`);
      if (!(await waitFor(async () => (await setup(s2)).muted === false, 2000))) v.push("the chip doesn't bring the sound back");
      return v;
    });

    await cell("screens:pop:saveAfterClose", async () => {
      const v = []; const { s1, s2 } = await two(true);
      await http("POST", "/apply", { path: pathOf("k3"), screen: s1 });
      await waitFor(async () => !(await setup(s1)).follows, 5000);
      await openPop(s2); await spy();
      // moved, closed and another screen's opened inside the 250 ms before it is saved
      await setIn("volume", 33); await setIn("fpsCap", 48);
      await js(`document.querySelector("[data-screen-pop-back]").click(); document.querySelector('.screen-car [aria-label="Previous screen"]').click(); return true`); await sleep(30);
      await js(`document.querySelector(".screen-car-chip").click(); return true`);
      const at = await waitFor(() => popAt(), 1000), early = (await saves()).length;
      if (at !== s1) return [`the other screen's settings never opened (${J(at)}) — proved nothing`];
      if (early) return ["it was saved before the other one opened — proved nothing"];
      if (!(await waitFor(async () => { const x = await setup(s2); return x.volume === 33 && x.fpsCap === 48; }, 2000))) v.push(`VIRTUAL-2 has ${J(await setup(s2))} (want volume 33, cap 48)`);
      const other = await setup(s1); if (other.volume !== null || other.fpsCap !== null) v.push(`VIRTUAL-1 took them: ${J(other)}`);
      return v;
    });

    await cell("screens:pop:lateFailure", async () => {
      const v = []; const { s2 } = await two();
      // the next save of that screen is answered 500, 400 ms late
      const refuse = () => js(`const f = window.fetch; window.fetch = async (u, o) => { if (new URL(String(u), location.href).pathname !== "/screens/${s2}") return f(u, o); window.fetch = f; await new Promise((r) => setTimeout(r, 400)); return Response.json({ error: "No space left" }, { status: 500 }); }; return true`);
      const said = () => js(`return { pop: document.querySelector('.screen-pop .notice:not(.out)')?.textContent ?? null, line: document.querySelector('.playlist-bar .st-layer[data-st="status"]:not(.out)')?.textContent ?? null }`);
      await openPop(s2); await refuse(); await js(`${ROW("name")}.querySelector("input").focus(); return true`); await setIn("name", "Desk"); await key("Return");
      if (!(await waitFor(async () => (await said()).pop === "No space left", 2000))) v.push(`open: ${J(await said())} (want it in the settings)`);
      if ((await said()).line) v.push(`open: the line says it too: ${J(await said())}`);
      await closePop(); await openPop(s2); await refuse();
      await js(`${ROW("name")}.querySelector("input").focus(); return true`); await setIn("name", "Desk"); await closePop();
      if (await popAt()) return [...v, "the click beside didn't close them — proved nothing"];
      if (!(await waitFor(async () => (await said()).line === "No space left", 2000))) v.push(`closed: ${J(await said())} (want it on the Library's line)`);
      if ((await setup(s2)).name !== "VIRTUAL-2") v.push("the name was saved — proved nothing");
      return v;
    });

    await cell("screens:pop:follower", async () => {
      const v = []; const { s2 } = await two();
      await openPop(s2);
      const three = async () => Object.fromEntries(await Promise.all(["volume", "speed", "fpsCap"].map(async (r) => [r, await rowIs(r)])));
      for (const [r, x] of Object.entries(await three())) if (!x.off || !x.dis || !/follows All/.test(x.why)) v.push(`${r} on a follower: ${J(x)} (want it resting, with the reason)`);
      // (Scenes rests here for its own reason: Play scenes is off)
      if ((await rowIs("name")).off || /follows All/.test((await rowIs("scenes")).why)) v.push("the rows that are the screen's own rest too");
      const y0 = await js(`return [...document.querySelectorAll(${J(POP + " .srow")})].map((e) => Math.round(e.getBoundingClientRect().y))`);
      await http("POST", "/apply", { path: pathOf("k2"), screen: s2 });
      if (!(await waitFor(async () => Object.values(await three()).every((x) => !x.off && !x.dis), 3000))) v.push(`its own wallpaper while it is open: ${J(await three())} (want the rows live)`);
      const y1 = await js(`return [...document.querySelectorAll(${J(POP + " .srow")})].map((e) => Math.round(e.getBoundingClientRect().y))`);
      if (J(y0) !== J(y1)) v.push(`the rows moved: ${J(y0)} → ${J(y1)}`);
      // and back, with a value still to be saved: it is the screen's no more, nothing is sent
      await spy(); await setIn("speed", 2); await http("POST", `/screens/${s2}`, { follow: true });
      if (!(await waitFor(async () => Object.values(await three()).every((x) => x.off), 3000))) v.push(`back on All: ${J(await three())} (want the rows resting)`);
      await sleep(500); const s = await setup(s2);
      if (s.speed !== null || !s.follows) v.push(`VIRTUAL-2 after it: ${J(s)} (want it following, no speed of its own)`);
      if ((await js(`return document.querySelector('.notice[data-notice="screen"]')?.textContent ?? null`))) v.push("an error is shown for it");
      return v;
    });

    await cell("screens:pop:followAll", async () => {
      const v = []; const { s2 } = await two(true); const all = (await shown())["VIRTUAL-1"];
      await openPop(s2);
      const choose = async (label) => { await clickAt(`${ROW("playlist")}.querySelector(".sel")`); await sleep(200); await clickAt(`[...document.querySelectorAll(".sel-pop .sel-opt")].find((o) => o.textContent === ${J(label)})`); };
      await choose("Follow All");
      if (!(await waitFor(async () => { const s = await shown(); return !s.switching && s["VIRTUAL-2"].src === s["VIRTUAL-1"].src && (await setup(s2)).follows; }, 8000, 100))) v.push(`Follow All: ${J(await shown())}`);
      if ((await shown())["VIRTUAL-1"].src !== all.src) v.push("Follow All changed the other screen");
      if ((await popAt()) !== s2) v.push("the settings closed by it");
      // its own again, then Follow All with a save answered late, and at once a wallpaper from the Library: that wins. The
      // double-click beside the settings that closes them doesn't play the card under it with its second press
      await http("POST", "/apply", { path: pathOf("k2"), screen: s2 });
      if (!(await waitFor(async () => !(await setup(s2)).follows && !(await shown()).switching && !(await js(`return ${ROW("playlist")}.querySelector(".sel").textContent`)).includes("Follow All"), 8000, 100))) return ["VIRTUAL-2 never got its own k2 — proved nothing"];
      await spy(); await js(`const f = window.fetch; window.fetch = async (u, o) => { if (o?.method === "POST" && String(o.body).includes('"follow"')) { window.fetch = f; await new Promise((r) => setTimeout(r, 2500)); } return f(u, o); }; return true`);
      await choose("Follow All"); await sleep(300);
      // a spot of a card the settings leave clear
      const c3 = await js(`for (const c of document.querySelectorAll(".lib-scroll .card .thumb-wrap")) { const b = c.getBoundingClientRect();
        for (let x = Math.round(b.left) + 8; x < b.right - 8; x += 8) { const y = Math.round(b.bottom) - 12; if (document.elementFromPoint(x, y)?.closest("[data-screen-pop-back]")) return { x, y }; } } return null`);
      if (!c3) return ["no card clear of the settings — proved nothing"];
      for (const n of [1, 2]) { const p = { x: c3.x, y: c3.y, button: "left", clickCount: n }; send({ type: "mouseDown", ...p }); send({ type: "mouseUp", ...p }); await sleep(60); }
      await sleep(700); const early = await saves(/^\/apply/);
      if ((await popAt()) || early.length) v.push(`a double-click beside the settings: ${J(await popAt())} open, played ${J(early)} (want them closed, nothing played)`);
      await clickAt(cardSel("k3")); await sleep(3000);
      if (!(await waitFor(async () => { const s = await shown(); return !s.switching && base(s["VIRTUAL-2"].path) === base(pathOf("k3")) && !(await setup(s2)).follows; }, 5000, 100))) v.push(`k3 clicked after Follow All: ${J(await shown())}, follows ${J((await setup(s2)).follows)}`);
      return v;
    });

    await cell("screens:pop:playlist", async () => {
      const v = []; const { s1, s2 } = await two();
      const list = (t) => ({ videoPaths: t.map(pathOf), settings: { switchWhenVideoEnds: false, intervalSeconds: 600 } });
      await http("POST", "/playlist/save", { name: "pop-list", playlist: list(["k3", "k4"]) });
      try {
        await load(); await spy(); await openPop(s2);
        const choose = async (label) => { await clickAt(`${ROW("playlist")}.querySelector(".sel")`); await sleep(200); await clickAt(`[...document.querySelectorAll(".sel-pop .sel-opt")].find((o) => o.textContent === ${J(label)})`); };
        const now = () => js(`return ${ROW("playlist")}.querySelector(".sel-val").textContent`);
        if ((await now()) !== "Follow All") v.push(`a follower's Playlist says ${J(await now())}`);
        await choose("pop-list");
        // the selection moves on meanwhile: it is still the screen it was chosen for
        await http("POST", "/screens/picked", { id: s1 });
        if (!(await waitFor(async () => { const s = await shown(); return !s.switching && base(s["VIRTUAL-2"].path) === base(pathOf("k3")); }, 8000, 100))) v.push(`VIRTUAL-2 shows ${J(await shown())} (want k3)`);
        if (base((await shown())["VIRTUAL-1"].path) !== base(pathOf("k1"))) v.push("VIRTUAL-1 plays it too");
        if (!(await waitFor(async () => (await now()) === "pop-list", 3000))) v.push(`Playlist says ${J(await now())} (want "pop-list")`);
        await choose("Follow All"); await waitFor(async () => (await setup(s2)).follows, 5000); await sleep(400);
        await choose("Its own playlist");
        if (!(await waitFor(async () => { const s = await shown(); return !s.switching && !(await setup(s2)).follows && ["k3", "k4"].some((t) => base(s["VIRTUAL-2"].path) === base(pathOf(t))); }, 8000, 100))) v.push(`its own playlist again: ${J(await shown())}`);
        if (!(await waitFor(async () => (await now()) === "pop-list", 3000))) v.push(`its own playlist lost its name: ${J(await now())}`);
      } finally { await http("POST", `/screens/${s2}`, { follow: true }); }
      return v;
    });

    await cell("screens:pop:lateList", async () => {
      const v = []; const { s2 } = await two(true);
      await http("POST", "/playlist/save", { name: "pop-late", playlist: { videoPaths: ["k3", "k4"].map(pathOf), settings: { switchWhenVideoEnds: false, intervalSeconds: 600 } } });
      await load(); await spy(); await openPop(s2);
      const choose = async (label) => { await clickAt(`${ROW("playlist")}.querySelector(".sel")`); await sleep(200); await clickAt(`[...document.querySelectorAll(".sel-pop .sel-opt")].find((o) => o.textContent === ${J(label)})`); };
      await js(`window.__plays = 0; window.__held = false; const f = window.fetch; window.fetch = async (u, o) => { const p = new URL(String(u), location.href).pathname; if (p === "/playlist/play") window.__plays++;
        if (p === "/playlist/load") { window.__held = true; await new Promise((r) => setTimeout(r, 2500)); window.__held = false; } return f(u, o); }; return true`);
      await choose("pop-late"); await sleep(200); await choose("Follow All");
      if (!(await js(`return window.__held`))) return ["the list was read before Follow All was chosen — proved nothing"];
      if (!(await waitFor(async () => (await setup(s2)).follows, 2000))) v.push("Follow All wasn't saved");
      await sleep(3500);
      const n = await js(`return window.__plays`); if (n) v.push(`the list chosen before played after it (${n})`);
      if (!(await setup(s2)).follows) v.push(`it has its own again: ${J(await shown())}`);
      await js(`window.__plays = 0; return true`); await choose("pop-late"); await sleep(200); await closePop();
      await clickAt(`document.querySelector(".topbar .glow-stop:not(.out)")`);
      if (!(await js(`return window.__held`))) return [...v, "the list was read before Stop was pressed — proved nothing"];
      await sleep(3500);
      if (await js(`return window.__plays`)) v.push("the list chosen before Stop played after it");
      return v;
    });

    await cell("screens:pop:scenes", async () => {
      const v = []; const s0 = (await http("GET", "/settings")).json;
      await http("POST", "/settings", { allowScenes: true });
      const { s1, s2 } = await two();
      const dim = () => js(`const c = [...document.querySelectorAll(".lib-scroll .card")]; return { scenes: c.filter((x) => x.querySelector("[data-card-blocked]")).length, dimmed: c.filter((x) => x.matches(".blocked")).length, why: [...new Set(c.map((x) => x.querySelector('.type-ico.lock.on')?.title).filter(Boolean))], videos: c.filter((x) => x.matches(".blocked") && !x.querySelector("[data-card-blocked]")).length }`);
      try {
        if (!(await dim()).scenes) return ["no scene card in the library — proved nothing"];
        await openPop(s2); await clickAt(`${ROW("scenes")}.querySelector("input")`);
        if (!(await waitFor(async () => !(await setup(s2)).allowScenes, 3000))) v.push("the box doesn't save it");
        await closePop();
        const want = "VIRTUAL-2 doesn't allow scenes";
        const all = async (on, when) => { const d = await waitFor(async () => { const x = await dim(); return x.dimmed === (on ? x.scenes : 0) ? x : null; }, 3000) ?? await dim();
          if (d.dimmed !== (on ? d.scenes : 0) || d.videos || (on && J(d.why) !== J([want]))) v.push(`${when}: ${J(d)} (want ${on ? `every scene dimmed, saying ${J(want)}` : "none dimmed"})`); };
        await all(true, "that screen selected");
        await pick("all"); await all(true, "All selected");
        const was = J(await shown()); await spy();
        await clickAt(`document.querySelector(".lib-scroll .card.blocked .thumb-wrap")`); await sleep(700);
        if ((await saves(/^\/apply/)).length || J(await shown()) !== was) v.push("a click on a dimmed scene was sent");
        const line = await js(`return document.querySelector(".playlist-bar-head .status")?.textContent`); if (!line?.includes(want)) v.push(`the line says ${J(line)} (want ${J(want)})`);
        await shot("pop-scenes", 420);
        await pick(s1); await all(false, "the other screen selected");
      } finally { await http("POST", `/screens/${s2}`, { allowScenes: true }); await http("POST", "/settings", { allowScenes: s0.allowScenes }); }
      return v;
    });

    // both outputs' scene_fps as the player has them
    const rates = async () => { const r = []; for (const [n] of OUTPUTS) r.push((await ctl.call("get", { path: `out:${n}.scene_fps` })).value); return J(r); };
    const ratesAre = (...want) => waitFor(async () => (await rates()) === J(want), 3000);

    await cell("screens:pop:sceneFps", async () => {
      const v = []; const { s2 } = await two();
      const own = async () => (await setup(s2)).sceneFps, ys = () => js(`return JSON.stringify([...document.querySelectorAll(${J(POP + " .srow")})].map((e) => [e.dataset.sideRow, Math.round(e.getBoundingClientRect().y)]))`);
      try {
        await openPop(s2); if ((await rowsOf()).includes("sceneFps")) v.push("Scene frame rate is there with Play scenes off"); await closePop();
        await http("POST", "/settings", { allowScenes: true, sceneFps: 15 }); await load(); await openPop(s2);
        if (!(await waitFor(async () => (await rowsOf()).includes("sceneFps"), 2000))) return [`no Scene frame rate row: ${J(await rowsOf())}`];
        const rows = await rowsOf(), r0 = await rowIs("sceneFps"), y0 = await ys();
        if (rows[rows.indexOf("sceneFps") - 1] !== "fpsCap") v.push(`it isn't under Frame rate cap: ${J(rows)}`);
        if (r0.off || r0.dis || r0.own || r0.value !== "15") v.push(`on a follower with none of its own: ${J(r0)} (want it live, the global 15)`);
        await setIn("sceneFps", 40);
        if (!(await waitFor(async () => (await own()) === 40, 2000)) || !(await ratesAre(15, 40))) v.push(`40: saved ${await own()}, the outputs at ${await rates()} (want [15,40])`);
        if (!(await rowIs("sceneFps")).own || (await ys()) !== y0) v.push(`with its own: ${J(await rowIs("sceneFps"))}, rows ${await ys()} (were ${y0})`);
        await http("POST", "/settings", { sceneFps: 24 });
        if (!(await ratesAre(24, 40))) v.push(`the global at 24: ${await rates()} (want [24,40])`);
        await closePop(); await load(); await openPop(s2); // the page reads the global it didn't set itself
        await http("POST", "/apply", { path: pathOf("k2"), screen: s2 });
        if (!(await waitFor(async () => !(await setup(s2)).follows && !(await shown()).switching, 8000, 100))) v.push(`k2 never became its own wallpaper: ${J(await setup(s2))}`);
        if ((await rowIs("sceneFps")).value !== "40" || !(await ratesAre(24, 40))) v.push(`its own wallpaper: ${J(await rowIs("sceneFps"))}, ${await rates()}`);
        await clickAt(`${ROW("sceneFps")}.querySelector(".mini.ico")`);
        if (!(await waitFor(async () => (await own()) === null, 2000)) || !(await ratesAre(24, 24)) || (await rowIs("sceneFps")).value !== "24") v.push(`Global: saved ${await own()}, ${await rates()}, ${J(await rowIs("sceneFps"))} (want none, the global 24)`);
        await setIn("sceneFps", 0);
        if (!(await waitFor(async () => (await own()) === 0, 2000)) || !(await ratesAre(24, 0))) v.push(`0: saved ${await own()}, ${await rates()} (want [24,0])`);
        await clickAt(`${ROW("scenes")}.querySelector("input")`);
        if (!(await waitFor(async () => { const r = await rowIs("sceneFps"); return r.off && r.dis && /plays no scenes/.test(r.why); }, 2000))) v.push(`scenes off here: ${J(await rowIs("sceneFps"))} (want it resting, saying why)`);
        await clickAt(`${ROW("scenes")}.querySelector("input")`);
        if (!(await waitFor(async () => !(await rowIs("sceneFps")).off, 2000)) || (await own()) !== 0) v.push(`scenes on again: ${J(await rowIs("sceneFps"))}, saved ${await own()}`);
      } finally { await closePop(); await http("POST", "/settings", { allowScenes: false, sceneFps: 15 }); await two(); }
      return v;
    });

    await cell("screens:pop:dontUse", async () => {
      const v = []; const { s1, s2 } = await two();
      try {
        await openPop(s2); await clickAt(`${ROW("dontUse")}.querySelector("input")`);
        if (!(await waitFor(async () => { const s = await shown(); return !s["VIRTUAL-2"].src && s["VIRTUAL-1"].src; }, 5000, 100))) v.push(`VIRTUAL-2 still shows ${J(await shown())}`);
        if ((await popAt()) !== s2) v.push("the settings closed: no way to undo it here");
        if (!(await waitFor(async () => (await car())?.n === 1, 2000))) v.push(`the carousel has ${(await car())?.n} entries (want the one screen left)`);
        if (!(await rowIs("playlist")).off) v.push("its Playlist can still be chosen");
        await closePop();
        // the one left can't go too, and says why; the other comes back from there
        await clickAt(`document.querySelector(".screen-car-chip")`); await sleep(350);
        const last = await rowIs("dontUse");
        if ((await popAt()) !== s1 || !last?.dis || last.why !== "VIRTUAL-1 is the last screen in use") v.push(`the last screen's box: ${J(last)}`);
        await clickAt(`document.querySelector(${J(`${POP} [data-follower="${s2}"] button`)})`);
        if (!(await waitFor(async () => { const s = await shown(); return s["VIRTUAL-2"].src && (await setup(s2)).use; }, 5000, 100))) v.push(`Use it: ${J(await setup(s2))}, ${J(await shown())}`);
      } finally { await http("POST", `/screens/${s2}`, { use: true }); }
      return v;
    });

    await cell("screens:pop:unplugged", async () => {
      const v = []; const { s2 } = await two(true);
      try {
        await openPop(s2); await setIn("volume", 21); await js(`${ROW("name")}.querySelector("input").focus(); return true`); await setIn("name", "Gone");
        await unplug("VIRTUAL-2");
        if (!(await waitFor(async () => (await popAt()) === null, 3000))) v.push(`it stays open on ${J(await popAt())}`);
        if (!(await waitFor(async () => (await car())?.sel !== s2, 2000))) v.push("the selection stays on it");
        await sleep(500);
        const err = await js(`return document.querySelector('.notice[data-notice="screen"]')?.textContent ?? null`); if (err) v.push(`it says ${J(err)}`);
        const s = await setup(s2); if (s.name !== "VIRTUAL-2") v.push(`the name being typed was saved: ${J(s.name)}`);
        const wrong = (await saves()).filter((x) => x[0] !== `/screens/${s2}`); if (wrong.length) v.push(`something was saved on another screen: ${J(wrong)}`);
        await plug("VIRTUAL-2"); await waitFor(async () => (await setup(s2)).connected, 5000); await sleep(800);
        if (await popAt()) v.push("plugged back, it opens again by itself");
      } finally { await plug("VIRTUAL-2"); await waitFor(async () => (await setup(s2)).connected, 5000); await http("POST", `/screens/${s2}`, { follow: true }); }
      return v;
    });

    await cell("screens:pop:onlyUnused", async () => {
      const v = []; const { s1, s2 } = await two(); let s3 = null;
      try {
        await plug("VIRTUAL-3"); if (!(await waitFor(async () => (await screens()).screens.filter((s) => s.connected).length === 3, 5000))) return ["no third screen — proved nothing"];
        s3 = await idOf("VIRTUAL-3");
        for (const id of [s2, s3]) await http("POST", `/screens/${id}`, { use: false });
        await unplug("VIRTUAL-1");
        if (!(await waitFor(async () => !(await setup(s1)).connected, 5000))) return ["VIRTUAL-1 never went — proved nothing"];
        const [a, b] = (await screens()).screens.filter((s) => s.connected);
        const c = await waitFor(async () => { const x = await car(); return x?.n === 1 && x.name === a.name ? x : null; }, 3000);
        if (!c) return [`only unused screens connected: the carousel is ${J(await car())} (want ${a.name}'s chip)`];
        if (c.arrows.length || c.dots) v.push(`the chip isn't alone: ${J(c)}`);
        if (!(await js(`return !!document.querySelector(".screen-car-face:not(.out) .screen-pic")`))) v.push("the chip has no picture");
        const on = async (t) => { const p = (await ctl.call("get", { path: `lay:${a.connector}:main.content` })).value; return !!p && base((await ctl.call("get", { path: `${p}.path` })).value) === base(pathOf(t)); };
        await clickAt(cardSel("k3"));
        if (!(await waitFor(() => on("k3"), 8000, 100))) v.push(`a click on k3 isn't shown on ${a.name}`);
        const st = await screens(); if (st.picked !== "all" || !st.screens.find((s) => s.id === a.id).follows) v.push(`the click gave it its own, or picked it: ${J([st.picked, st.screens.find((s) => s.id === a.id)])}`);
        await clickAt(`document.querySelector(".screen-car-chip")`); await sleep(350);
        const box = await rowIs("dontUse");
        if ((await popAt()) !== a.id || !box?.value || box.dis) v.push(`its settings: ${J(await popAt())}, "Don't use" ${J(box)} (want it ticked and live)`);
        if ((await js(`return document.querySelector(${J(`${POP} [data-follower="${b.id}"] button`)})?.textContent`)) !== "Use it") v.push(`${b.name} isn't offered`);
        await shot("pop-only-unused", 640);
        await clickAt(`${ROW("dontUse")}.querySelector("input")`);
        if (!(await waitFor(async () => (await setup(a.id)).use, 3000))) v.push("unticking it doesn't use it again");
        await sleep(300); if ((await car())?.sel !== a.id || (await popAt()) !== a.id) v.push(`after it: ${J(await car())}, settings of ${J(await popAt())}`);
        // …and with one unused screen left alone the box is still there
        await closePop(); await http("POST", `/screens/${b.id}`, { use: true }); await http("POST", `/screens/${a.id}`, { use: false });
        await unplug(b.connector); await waitFor(async () => !(await setup(b.id)).connected, 5000); await waitFor(async () => (await car())?.name === a.name, 3000);
        await clickAt(`document.querySelector(".screen-car-chip")`); await sleep(350);
        const alone = await rowIs("dontUse"); if (!alone?.value || alone.dis) v.push(`the only screen connected: "Don't use" ${J(alone)} (want it ticked and live)`);
      } finally {
        await plug("VIRTUAL-1"); await plug("VIRTUAL-2"); await waitFor(async () => (await setup(s1)).connected && (await setup(s2)).connected, 5000);
        for (const id of [s2, s3]) if (id) await http("POST", `/screens/${id}`, { use: true });
        await unplug("VIRTUAL-3").catch(() => {});
      }
      return v;
    });

    await cell("screens:pop:single", async () => {
      const v = []; const { s1 } = await two();
      try {
        await unplug("VIRTUAL-2");
        if (!(await waitFor(async () => (await car())?.n === 1, 3000))) return [`one screen left: still ${J(await car())}`];
        await clickAt(`document.querySelector(".screen-car-chip")`); await sleep(350);
        if ((await popAt()) !== s1 || J(await rowsOf()) !== J(["name", "fit", "scenes"])) v.push(`one screen's settings: ${J(await popAt())} ${J(await rowsOf())} (want ${s1}: name, fit, scenes)`);
        if (await js(`return /All plays|Follow All/.test(document.querySelector(${J(POP)}).textContent)`)) v.push("it speaks of All with one screen");
        const fit = async () => (await ctl.call("get", { path: "lay:VIRTUAL-1:main.fit" })).value;
        await clickAt(`[...${ROW("fit")}.querySelectorAll("[role=radio]")].find((b) => b.textContent === "Fit")`);
        if (!(await waitFor(async () => (await fit()) === "fit", 3000))) v.push(`Fit: the player has ${J(await fit())}`);
        await closePop(); await http("POST", "/settings", { allowScenes: true, sceneFps: 15 }); await load(); await openPop(s1);
        if (J(await rowsOf()) !== J(["name", "fit", "sceneFps", "scenes"])) return [...v, `with Play scenes on: ${J(await rowsOf())}`];
        const rate = async () => (await ctl.call("get", { path: "out:VIRTUAL-1.scene_fps" })).value, r0 = await rowIs("sceneFps");
        if (r0.off || r0.dis || r0.value !== "15") v.push(`its scene frame rate: ${J(r0)} (want it live, the global 15)`);
        await setIn("sceneFps", 40);
        if (!(await waitFor(async () => (await rate()) === 40, 3000))) v.push(`40: the player has ${J(await rate())}`);
        await clickAt(`${ROW("scenes")}.querySelector("input")`);
        const grey = async () => +(await js(`return getComputedStyle(${ROW("sceneFps")}).opacity`));
        if (!(await waitFor(async () => { const r = await rowIs("sceneFps"); return r.off && r.dis && /plays no scenes/.test(r.why) && (await grey()) < 0.5; }, 2000))) v.push(`scenes off here: ${J(await rowIs("sceneFps"))}, opacity ${await grey()} (want it greyed, saying why)`);
        await shot("pop-single-rate", 520);
      } finally { await closePop(); await plug("VIRTUAL-2"); await http("POST", `/screens/${s1}`, { fit: null, allowScenes: true, sceneFps: null }); await http("POST", "/settings", { allowScenes: false, sceneFps: 15 }); }
      return v;
    });

    await cell("screens:all:followers", async () => {
      const v = []; const { s1, s2 } = await two(true);
      await openPop("all");
      const list = () => js(`return [...document.querySelectorAll(${J(POP + " [data-follower]")})].map((r) => [r.dataset.follower, r.querySelector(".shint").textContent, r.querySelector("button").disabled])`);
      if (J(await list()) !== J([[s1, "Follows All", true], [s2, "Has its own", false]])) v.push(`the screens: ${J(await list())}`);
      await clickAt(`document.querySelector('[data-follower="${s2}"] button')`);
      if (!(await waitFor(async () => (await setup(s2)).follows && (await shown())["VIRTUAL-2"].src === (await shown())["VIRTUAL-1"].src, 8000, 100))) v.push(`Follow All: ${J(await setup(s2))}`);
      if (!(await waitFor(async () => J(await list()) === J([[s1, "Follows All", true], [s2, "Follows All", true]]), 2000))) v.push(`after it: ${J(await list())}`);
      return v;
    });

    await cell("screens:all:reach", async () => {
      const v = []; const { s2 } = await two(true);
      const opt = (r, t) => `[...${ROW(r)}.querySelectorAll("[role=radio]")].find((b) => b.textContent === ${J(t)})`;
      try {
        await openPop("all"); await clickAt(opt("keybinds", "The screen picked here"));
        if (!(await waitFor(async () => (await screens()).keybinds === "picked", 3000))) v.push(`saved ${J((await screens()).keybinds)} (want picked)`);
        await closePop(); await pick(s2); await sleep(400);
        await http("POST", "/action", { name: "random" }); // what a keybind runs, no screen named
        if (!(await waitFor(async () => { const s = await shown(); return !s.switching && base(s["VIRTUAL-2"].path) !== base(pathOf("k2")); }, 8000, 100))) v.push("a Random with no screen named didn't act on the picked screen");
        if (base((await settled())?.["VIRTUAL-1"].path) !== base(pathOf("k1"))) v.push("it acted on the other screen too");
      } finally { await http("POST", "/screens/all", { keybinds: "all" }); await http("POST", `/screens/${s2}`, { follow: true }); }
      return v;
    });

    await cell("screens:all:focused", async () => {
      const v = []; const { s2 } = await two(true); let srv = null, on = "VIRTUAL-2";
      const dir = path.join(E.XDG_RUNTIME_DIR, "hypr", "probe"), at = path.join(dir, ".socket.sock");
      const row = () => js(`const r = ${ROW("keybinds")}, g = r.querySelector("[role=radiogroup]"); return { opts: [...r.querySelectorAll("[role=radio]")].map((b) => b.textContent),
        on: r.querySelector('[role=radio][aria-checked="true"]')?.textContent, hint: r.querySelector(".shint")?.textContent ?? "",
        cut: [...r.querySelectorAll("[role=radio]")].filter((b) => b.scrollWidth > b.clientWidth + 1 || b.getBoundingClientRect().height > 40).map((b) => b.textContent), over: g.scrollWidth - g.clientWidth }`);
      const THREE = ["All screens", "Picked here", "Focused screen"];
      try {
        // no compositor to ask: not offered, but a choice made before still shows, and says what it does
        await openPop("all"); const none = await row(); if (J(none.opts) !== J(["All screens", "The screen picked here"]) || none.hint) v.push(`nothing to ask: ${J(none)}`);
        await closePop(); await http("POST", "/screens/all", { keybinds: "focused" }); await sleep(300); await openPop("all");
        const kept = await row(); if (J(kept.opts) !== J(THREE) || kept.on !== THREE[2] || !/act on all/.test(kept.hint)) v.push(`chosen, nothing to ask: ${J(kept)}`);
        await closePop();
        // a stand-in for Hyprland's socket in this run's own runtime dir
        fs.mkdirSync(dir, { recursive: true });
        srv = net.createServer((c) => { c.on("error", () => {}); c.once("data", () => c.end(J(["VIRTUAL-1", "VIRTUAL-2"].map((name) => ({ name, make: "", model: "", serial: "", focused: name === on }))))); });
        await new Promise((ok, no) => { srv.once("error", no); srv.listen(at, ok); });
        if (!(await screens()).knowsFocus) return ["the backend never asked the stand-in — proved nothing"];
        await http("POST", "/screens/all", { keybinds: "all" }); await sleep(400);
        await openPop("all"); const has = await row();
        if (J(has.opts) !== J(THREE) || has.on !== "All screens" || has.hint || has.cut.length || has.over > 0) v.push(`one to ask: ${J(has)} (want the three, none cut)`);
        await shot("all-focused", 640);
        for (const z of [1.25, 1.5]) { win.webContents.setZoomFactor(z); await sleep(250); const big = await row(); if (big.cut.length || big.over > 0) v.push(`at ${z}× the text size: ${J(big.cut)} cut`); }
        win.webContents.setZoomFactor(1); await sleep(250);
        await clickAt(`[...${ROW("keybinds")}.querySelectorAll("[role=radio]")].find((b) => b.textContent === ${J(THREE[2])})`);
        if (!(await waitFor(async () => (await screens()).keybinds === "focused", 3000))) v.push(`saved ${J((await screens()).keybinds)} (want focused)`);
        await closePop(); await http("POST", "/action", { name: "random" });
        if (!(await waitFor(async () => { const s = await shown(); return !s.switching && base(s["VIRTUAL-2"].path) !== base(pathOf("k2")); }, 8000, 100))) v.push("a Random didn't act on the focused screen");
        if (base((await settled())?.["VIRTUAL-1"].path) !== base(pathOf("k1"))) v.push("it acted on the other screen too");
      } finally {
        win.webContents.setZoomFactor(1); await new Promise((ok) => (srv ? srv.close(ok) : ok())); fs.rmSync(dir, { recursive: true, force: true }); await screens();
        await http("POST", "/screens/all", { keybinds: "all" }); await http("POST", `/screens/${s2}`, { follow: true });
      }
      return v;
    });

    // "Sound from": the list as shown, one row per entry, and the gains of what each screen plays
    const LIST = `${ROW("sound")}.querySelector(".ord")`;
    const rows = () => js(`return [...${LIST}.children].map((r) => ({ id: r.dataset.ordId, name: r.querySelector(".ord-name").textContent, note: r.querySelector(".ord-note").textContent,
      dim: +getComputedStyle(r).opacity < 0.6, now: r.hasAttribute("data-now") }))`);
    const order = async () => (await rows()).map((r) => r.id);
    const heardOn = async (n) => { const src = (await shown())[n].src; return (await ctl.call("get", { path: `${src}.gain.heard` })).value > -90; };
    const hears = (one, two) => waitFor(async () => (await heardOn("VIRTUAL-1")) === one && (await heardOn("VIRTUAL-2")) === two, 3000);
    // a third screen's entry from an earlier cell stays in the list, unplugged: only the four that matter
    const four = (s1, s2) => (l) => l.filter((id) => [s1, s2, "all", "loudest"].includes(id));

    await cell("screens:all:sound", async () => {
      const v = []; const { s1, s2 } = await two(true), of = four(s1, s2);
      if (!(await hears(true, true))) return ["both screens aren't heard under All screens — proved nothing"];
      await openPop("all"); await js(`${LIST}.scrollIntoView({ block: "center" }); return true`); await sleep(400);
      const r = await rows(), by = (id) => r.find((x) => x.id === id);
      if (J(of(r.map((x) => x.id))) !== J(["all", s1, s2, "loudest"])) v.push(`the list ${J(r)} (want All screens, both screens, Loudest)`);
      if (by(s1)?.name !== "Only VIRTUAL-1" || by("all")?.name !== "All screens" || by("loudest")?.name !== "Loudest") v.push(`its names ${J(r.map((x) => x.name))}`);
      if (by("all")?.dim || !by(s1)?.dim || !by(s2)?.dim || !by("loudest")?.dim) v.push(`under All screens nothing is reached, so all of it is dimmed: ${J(r)}`);
      if (by("all")?.note !== "heard now" || r.filter((x) => x.now).length !== 1) v.push(`the entry that acts: ${J(r)} (want All screens alone, "heard now")`);
      const fit = await js(`const l = ${LIST}, p = document.querySelector(".screen-pop"), b = p.getBoundingClientRect(); return { over: l.scrollWidth - l.clientWidth, side: p.querySelector(".screen-pop-scroll").scrollWidth - p.querySelector(".screen-pop-scroll").clientWidth, bottom: innerHeight - b.bottom }`);
      if (fit.over > 0 || fit.side > 0 || fit.bottom < 0) v.push(`it doesn't fit: ${J(fit)}`);
      await shot("all-sound", 640);
      // "heard now" is in the accent: under Settings → "Text shadow" its own tinted halo, never the plain offset copy
      const halo = await js(`const c = document.documentElement.classList, had = c.contains("text-shadow"), e = ${LIST}.querySelector("[data-now] .ord-note"); c.add("text-shadow");
        const s = getComputedStyle(e).textShadow; c.toggle("text-shadow", had); return s`);
      if (halo === "none" || /2px 1\.9px/.test(halo)) v.push(`Text shadow on: "heard now" carries ${halo} (want its tinted halo)`);
      // by keys: Tab reaches the button, Enter moves the screen one up, above All screens
      await js(`document.documentElement.classList.add("kbd-nav"); ${LIST}.querySelector('[data-ord-id="${s1}"] [data-ord-move="up"]').focus({ preventScroll: true }); return true`);
      for (const type of ["keyDown", "char", "keyUp"]) send({ type, keyCode: type === "char" ? "\r" : "Enter" });
      if (!(await waitFor(async () => J(of(await order())) === J([s1, "all", s2, "loudest"]), 2000))) v.push(`Enter on VIRTUAL-1's up: ${J(await order())}`);
      if (!(await hears(true, false))) v.push(`Only VIRTUAL-1 on top: heard ${await heardOn("VIRTUAL-1")} / ${await heardOn("VIRTUAL-2")} (want the first alone)`);
      if (!(await waitFor(async () => J(of((await screens()).soundFrom)) === J([s1, "all", s2, "loudest"]), 3000))) v.push(`saved ${J((await screens()).soundFrom)}`);
      if (!(await waitFor(async () => { const n = await rows(); return n.find((x) => x.id === s1).note === "heard now" && !n.find((x) => x.id === "all").dim && n.filter((x) => x.now).length === 1; }, 2000))) v.push(`after the move: ${J(await rows())}`);
      await closePop(); await openPop(s2);
      const t = await js(`return [${ROW("volume")}.textContent, ${ROW("volume")}.title]`);
      if (!/silent/.test(t[0]) || !/Only what VIRTUAL-1 shows is heard/.test(t[1])) v.push(`the silent screen's Volume says ${J(t)}`);
      await closePop(); await js(`document.documentElement.classList.remove("kbd-nav"); return true`);
      return v;
    });

    // one row's drag to the top of the list, watched: → each frame's row tops
    const dragUp = async (id, tag) => {
      const at = await js(`const b = ${LIST}.querySelector('[data-ord-id="${id}"] .ord-label').getBoundingClientRect(), l = ${LIST}.getBoundingClientRect(); return { x: Math.round(b.x + 20), y: Math.round(b.y + b.height / 2), top: Math.round(l.top + 3) }`);
      await js(`window.__f = []; window.__run = true; const l = ${LIST}, t = () => { if (!window.__run) return; const y = l.getBoundingClientRect().top; window.__f.push([...l.children].filter((r) => r.dataset.ordId !== ${J(id)}).map((r) => [r.dataset.ordId, +(r.getBoundingClientRect().top - y).toFixed(1)])); requestAnimationFrame(t); }; t(); return true`);
      send({ type: "mouseMove", x: at.x, y: at.y }); send({ type: "mouseDown", x: at.x, y: at.y, button: "left", clickCount: 1 });
      for (let i = 1; i <= 12; i++) { send({ type: "mouseMove", x: at.x, y: Math.round(at.y + (at.top - at.y) * i / 12), button: "left", modifiers: ["leftButtonDown"] }); await sleep(30); }
      await sleep(250); await shot(`all-sound-drag-${tag}`, 640); send({ type: "mouseUp", x: at.x, y: at.top, button: "left", clickCount: 1 }); await sleep(600);
      return js("window.__run = false; return window.__f.map((f) => Object.fromEntries(f))");
    };
    // frames in which a row is on its way between where it started and where it rests
    const gliding = (frames) => { const a = frames[0], b = frames.at(-1); return frames.filter((f) => Object.keys(a).some((k) => Math.min(a[k], b[k]) + 1 < f[k] && f[k] < Math.max(a[k], b[k]) - 1)).length; };
    for (const on of [true, false]) await cell(`screens:all:soundDrag:${on ? "on" : "off"}`, async () => {
      const v = [];
      if (!on) await http("POST", "/settings", { morphs: false, glows: false, liveWallpaperBehindAllTabs: true });
      try {
        const { s1, s2 } = await two(true), of = four(s1, s2);
        await openPop("all"); await js(`${LIST}.scrollIntoView({ block: "center" }); return true`); await sleep(500);
        const frames = await dragUp(s2, on ? "on" : "off"), n = gliding(frames);
        if (on ? n < 3 : n > 0) v.push(`${n} frames with a row between its places (${frames.length} in all), want ${on ? "the others to glide aside" : "none: motion is off"}`);
        if (J(of(await order())) !== J([s2, "all", s1, "loudest"])) v.push(`VIRTUAL-2 dragged to the top: ${J(await order())}`);
        if (!(await hears(false, true))) v.push(`Only VIRTUAL-2 on top: heard ${await heardOn("VIRTUAL-1")} / ${await heardOn("VIRTUAL-2")}`);
        if (!(await waitFor(async () => J(of((await screens()).soundFrom)) === J([s2, "all", s1, "loudest"]), 3000))) v.push(`saved ${J((await screens()).soundFrom)}`);
      } finally { if (!on) await http("POST", "/settings", { morphs: true, glows: true, liveWallpaperBehindAllTabs: false }); }
      return v;
    });

    await cell("screens:all:soundGone", async () => {
      const v = []; const { s1, s2 } = await two(true), row = async (id) => (await rows()).find((x) => x.id === id);
      // a third one, so two are left: with one screen All's settings go
      await plug("VIRTUAL-3");
      if (!(await waitFor(async () => (await screens()).screens.some((s) => s.connector === "VIRTUAL-3" && s.connected), 6000))) { await unplug("VIRTUAL-3"); return ["no third screen — proved nothing"]; }
      await http("POST", "/screens/all", { soundFrom: [s2, s1, "all", "loudest"] });
      try {
        if (!(await hears(false, true))) return ["Only VIRTUAL-2 isn't what is heard — proved nothing"];
        await openPop("all"); await js(`${LIST}.scrollIntoView({ block: "center" }); return true`); await sleep(400);
        if ((await row(s2)).dim) v.push(`plugged in: ${J(await row(s2))}`);
        await unplug("VIRTUAL-2");
        if (!(await waitFor(async () => { const r = await row(s2); return r?.dim && r.note === "not connected"; }, 4000))) v.push(`unplugged: ${J(await row(s2))} (want it kept, dimmed, "not connected")`);
        await shot("all-sound-gone", 640);
        await http("POST", `/screens/${s1}`, { name: "Desk" });
        if (!(await waitFor(async () => (await row(s1)).name === "Only Desk", 2000))) v.push(`renamed: ${J(await row(s1))}`);
      } finally {
        await plug("VIRTUAL-2");
        await http("POST", `/screens/${s1}`, { name: "VIRTUAL-1" });
      }
      if (!(await waitFor(async () => { const r = await row(s2); return !r.dim && r.note === "heard now"; }, 6000))) v.push(`plugged in again: ${J(await row(s2))} (want it back, heard)`);
      if (J((await order()).slice(0, 2)) !== J([s2, s1])) v.push(`the order after: ${J(await order())}`);
      await closePop(); await unplug("VIRTUAL-3"); await sleep(500);
      return v;
    });

    const tiles = () => js(`return Object.fromEntries([...document.querySelectorAll(".screen-map-tile")].map((t) => { const b = t.getBoundingClientRect(); return [t.dataset.mapTile, { x: b.x + b.width / 2, y: b.y + b.height / 2, w: b.width, h: b.height, l: b.left, r: b.right }]; }))`);
    const placed = async (s1, s2) => { await http("POST", `/screens/${s1}`, { x: 0, y: 0 }); await http("POST", `/screens/${s2}`, { x: 640, y: 0 }); await openPop("all"); await sleep(500); await spy(); };
    const drag = async (id, dx, dy, end = "up") => { const t = (await tiles())[id], at = (k) => ({ x: Math.round(t.x + dx * k), y: Math.round(t.y - t.h / 4 + dy * k) });
      send({ type: "mouseMove", ...at(0) }); send({ type: "mouseDown", ...at(0), button: "left", clickCount: 1 });
      for (let i = 1; i <= 8; i++) { send({ type: "mouseMove", ...at(i / 8), button: "left", modifiers: ["leftButtonDown"] }); await sleep(20); }
      if (end === "escape") { await key("Escape"); }
      send({ type: "mouseUp", ...at(1), button: "left", clickCount: 1 }); };
    await cell("screens:map:drag", async () => {
      const v = []; const { s1, s2 } = await two();
      try {
        await placed(s1, s2); const t0 = await tiles();
        await drag(s2, -(t0[s1].w + t0[s2].w) * .9, 0);
        const ok = await waitFor(async () => { const a = await setup(s1), b = await setup(s2); return b.x + b.width === a.x ? [a, b] : null; }, 3000);
        if (!ok) v.push(`dropped on the other side: ${J([await setup(s1), await setup(s2)].map((s) => [s.x, s.y, s.width]))} (want it flush on the left)`);
        if ((await saves()).length !== 1) v.push(`saved ${J(await saves())} (want its place, once)`);
        await sleep(700); const t1 = await tiles();
        if (Math.abs(t1[s2].r - t1[s1].l) > 1) v.push(`the tiles don't touch: ${t1[s2].r} / ${t1[s1].l}`);
        for (const k of [s1, s2]) if (Math.abs(t1[k].w - t0[k].w) > 0.5) v.push(`${k}'s tile changed size: ${t0[k].w} → ${t1[k].w}`);
        await closePop();
        const order = []; for (let i = 0; i < 2; i++) { await next(); await sleep(350); order.push((await car()).sel); }
        if (J(order) !== J([s2, s1])) v.push(`the carousel goes ${J(order)} (want ${J([s2, s1])})`);
        const real = (await ctl.call("state")).outputs.map((o) => o.name); if (real.length !== 2) v.push(`the outputs changed: ${J(real)}`);
        // Escape while it is held lets go of it where it was, and leaves the settings open
        await openPop("all"); await spy(); await drag(s2, 90, 40, "escape"); await sleep(500);
        if ((await saves()).length) v.push(`a drag given up was saved: ${J(await saves())}`);
        if ((await popAt()) !== "all") v.push("Escape in a drag closed the settings");
      } finally { await http("POST", `/screens/${s1}`, { x: 0, y: 0 }); await http("POST", `/screens/${s2}`, { x: 640, y: 0 }); }
      return v;
    });

    await cell("screens:map:keys", async () => {
      const v = []; const { s1, s2 } = await two();
      try {
        await placed(s1, s2);
        await js(`document.querySelector('[data-map-tile="${s2}"]').focus(); return true`);
        const at = async () => { await sleep(500); const a = await setup(s1), b = await setup(s2); return b.x === a.x + a.width ? "right" : b.x + b.width === a.x ? "left" : b.y === a.y + a.height ? "under" : b.y + b.height === a.y ? "over" : J([b.x, b.y]); };
        const seen = new Set(); for (let i = 0; i < 12 && !seen.has("left"); i++) { await key("Left"); seen.add(await at()); }
        if (!seen.has("left") || [...seen].some((x) => x.startsWith("["))) v.push(`Left walks it ${J([...seen])} (want, always beside the other, to its left)`);
        if (!(await js(`return document.activeElement.dataset.mapTile === ${J(s2)}`))) v.push("the tile lost the focus");
        const g = await js(`return document.activeElement.getAttribute("aria-label")`); if (!/VIRTUAL-2.*arrow keys/.test(g)) v.push(`the tile is named ${J(g)}`);
      } finally { await http("POST", `/screens/${s1}`, { x: 0, y: 0 }); await http("POST", `/screens/${s2}`, { x: 640, y: 0 }); }
      return v;
    });

    await cell("screens:map:scaled", async () => {
      const v = []; const { s1, s2 } = await two(); const ids = [];
      try {
        // on the desktop: 640×360 (960×540 at 1.5) and 360×640 (540×960 at 1.5, turned), right of the two unscaled ones
        for (const [name, width, height, x, w, h] of [["VIRTUAL-3", 960, 540, 960, 640, 360], ["VIRTUAL-4", 540, 960, 1600, 360, 640]]) {
          await ctl.call("headless.add_output", { name, width, height, hz: 60, scale: 1.5 });
          const id = await waitFor(async () => { const s = (await screens()).screens.find((y) => y.connector === name); return s?.connected ? s.id : null; }, 5000);
          if (!id) return [`${name} never became a screen`];
          ids.push(id); await http("POST", `/screens/${id}`, { x, y: 0 });
          const s = await setup(id); if (J([s.width, s.height, s.logicalWidth, s.logicalHeight]) !== J([width, height, w, h])) v.push(`${name} on /screens: ${J([s.width, s.height, s.logicalWidth, s.logicalHeight])} (want ${J([width, height, w, h])})`);
        }
        await waitFor(async () => (await car())?.n === 5, 3000);
        await placed(s1, s2); await shot("map-scaled", 640);
        const t = await tiles(), row = [s1, s2, ...ids], near = (a, b) => Math.abs(a - b) <= 1;
        for (let i = 1; i < row.length; i++) if (!near(t[row[i - 1]].r, t[row[i]].l)) v.push(`tile ${i} starts at ${t[row[i]].l}, the one before it ends at ${t[row[i - 1]].r}`);
        if (!near(t[ids[0]].w, t[s1].w) || !near(t[ids[0]].h, t[s1].h)) v.push(`the scaled screen's tile is ${t[ids[0]].w}×${t[ids[0]].h}, the unscaled one's of its size ${t[s1].w}×${t[s1].h}`);
        if (!near(t[ids[1]].w, t[s1].h) || !near(t[ids[1]].h, t[s1].w)) v.push(`the turned screen's tile is ${t[ids[1]].w}×${t[ids[1]].h} (want ${t[s1].h}×${t[s1].w})`);
        if ((await saves()).length) v.push(`opening it saved ${J(await saves())}`);
        const c = await js(`return Object.fromEntries([...document.querySelectorAll(".screen-car-face:not(.out) .screen-car-tile")].map((e) => { const b = e.getBoundingClientRect(); return [e.dataset.tile, [b.width, b.height]]; }))`);
        if (Object.keys(c).length !== 4 || !near(c[ids[0]][0], c[s1][0]) || !near(c[ids[0]][1], c[s1][1]) || c[ids[1]][1] <= c[ids[1]][0]) v.push(`the carousel's All: ${J(c)} (want the scaled one as large as ${s1}, the turned one upright)`);
        // a screen no longer in use loses its picture
        const pic = () => js(`return document.querySelectorAll('[data-map-tile="${ids[0]}"] .screen-pic').length`), had = await pic();
        await http("POST", `/screens/${ids[0]}`, { use: false }); await sleep(1500);
        const o = await js(`const t = document.querySelector('[data-map-tile="${ids[0]}"]'); return t && [...t.querySelectorAll(".screen-pic")].map((e) => +getComputedStyle(e).opacity)`);
        if (!had || !o || o.some((x) => x > 0)) v.push(`out of use, its tile's pictures: ${had} before, then opacity ${J(o)} (want one, then none seen)`);
        await http("POST", `/screens/${ids[0]}`, { use: true });
      } finally {
        await closePop(); for (const id of ids) await http("POST", `/screens/${id}`, { x: 0, y: 0 });
        for (const n of ["VIRTUAL-3", "VIRTUAL-4"]) await unplug(n).catch(() => {});
      }
      return v;
    });

    // ---- a wallpaper set per screen, in its sidebar (PerScreen.tsx, itemPlace.ts) ----
    const SC = JSON.parse(E.LIASCAPE_SCENES || "[]");
    const SIDE = ".side-panel:not(.closing)", SROW = (r) => `document.querySelector('${SIDE} [data-side-row="${r}"]')`;
    const libOf = async (p) => (await http("GET", "/library")).json.find((i) => i.videoPath === p);
    const openItem = async (t) => {
      await js(`const c = ${cardSel(t)}; c.scrollIntoView({ block: "center" }); c.dispatchEvent(new MouseEvent("contextmenu", { bubbles: true, cancelable: true, clientX: 300, clientY: 300 })); return true`);
      if (!(await waitFor(() => js(`return !!${SROW("volume")} && !document.querySelector(".side-body.wait")`), 3000))) throw new Error(`${t}'s sidebar never opened`);
      await sleep(900);
    };
    const choice = () => js(`const s = ${SROW("perScreen")}?.querySelector(".seg"); if (!s) return null; const p = ${SROW("place")}; return { on: s.dataset.seg === "1", words: [...s.querySelectorAll(".seg-opt")].map((b) => b.textContent.trim()), place: p?.querySelector(".sel")?.textContent.trim() ?? null, who: p?.querySelector(".side-place-who")?.textContent ?? null }`);
    const choose = async (i) => { await clickAt(`${SROW("perScreen")}.querySelectorAll(".seg-opt")[${i}]`); if (!(await waitFor(async () => !!(await choice()).place === (i === 1), 3000))) throw new Error(`the choice never landed: ${J(await choice())}`); await sleep(500); };
    const pickPlace = async (name) => { await clickAt(`${SROW("place")}.querySelector(".sel")`); await sleep(250);
      const names = await js(`return [...document.querySelectorAll(".sel-pop .sel-opt")].map((o) => o.textContent.trim())`);
      await clickAt(`[...document.querySelectorAll(".sel-pop .sel-opt")].find((o) => o.textContent.trim() === ${J(name)})`); await sleep(350); return names; };
    const slide = async (r, val) => { await js(`const i = ${SROW(r)}.querySelector("input[type=range]"); Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value").set.call(i, ${J(String(val))}); i.dispatchEvent(new Event("input", { bubbles: true })); return true`); };
    const at = (r) => js(`const e = ${SROW(r)}; return e && { value: +e.querySelector("input").value, tag: e.querySelector(".side-global")?.textContent ?? null, back: e.querySelector(".mini.ico")?.textContent.trim() ?? null }`);
    const isAt = async (v, what, r, want) => { const got = await at(r); if (J(got) !== J(want)) v.push(`${what}: ${r} ${J(got)} (want ${J(want)})`); };
    // k2 on All and on VIRTUAL-2 as its own, its sidebar open, the carousel on All
    const bothK2 = async () => { const p = pathOf("k2"); await http("POST", "/library/per-screen", { path: p, on: false });
      for (const [r, b] of [["volume", { intValue: null }], ["speed", { doubleValue: null }]]) await http("POST", `/library/${r}`, { path: p, ...b });
      const s = await two(true); await http("POST", "/apply", { path: p }); await http("POST", "/apply", { path: p, screen: s.s2 });
      if (!(await waitFor(async () => { const x = await shown(); return !x.switching && OUTPUTS.every(([n]) => x[n].path === p) && x["VIRTUAL-1"].src !== x["VIRTUAL-2"].src; }, 9000, 100))) throw new Error("k2 never played on both");
      await sleep(400); await openItem("k2"); return { ...s, p, gl: (await http("GET", "/settings")).json.volume }; };
    const itemSpy = () => js(`if (!window.__isaves) { window.__isaves = []; const f = window.fetch; window.fetch = (u, o) => { const p = new URL(String(u), location.href).pathname; if (o?.method === "POST" && /^\\/(library\\/(volume|speed|per-screen|scene-props)|preview$)/.test(p)) window.__isaves.push([p, JSON.parse(o.body ?? "{}")]); return f(u, o); }; } window.__isaves.length = 0; return true`);
    const sent = () => js(`return window.__isaves`);

    await cell("screens:item:values", async () => {
      const v = []; const { s2, p, gl } = await bothK2(); const volumes = async (a, b, what) => { if (!(await gainIs("VIRTUAL-1", a)) || !(await gainIs("VIRTUAL-2", b))) v.push(`${what}: ${await gain("VIRTUAL-1")} / ${await gain("VIRTUAL-2")} dB (want ${a} % / ${b} %)`); };
      const c = await choice(); if (J(c) !== J({ on: false, words: ["Same everywhere", "Set per screen"], place: null, who: null })) v.push(`at first: ${J(c)}`);
      await itemSpy(); await choose(1);
      const c1 = await choice(); if (c1.place !== "All screens" || c1.who !== "VIRTUAL-1 follows it") v.push(`set per screen: ${J(c1)} (want All screens, which VIRTUAL-1 follows)`);
      await volumes(gl, gl, "turned on"); await isAt(v, "turned on", "volume", { value: gl, tag: "global", back: null });
      await slide("volume", 60); await volumes(60, gl, "60 % on All, live");
      await itemSpy(); const names = await pickPlace("VIRTUAL-2");
      if (J(names) !== J(["All screens", "VIRTUAL-2"])) v.push(`the picker offers ${J(names)}`);
      await isAt(v, "VIRTUAL-2 picked", "volume", { value: gl, tag: "global", back: null });
      await sleep(400); if ((await sent()).some((x) => x[1].place !== "all" || x[1].intValue !== 60)) v.push(`moving the picker sent ${J(await sent())}`);
      await volumes(60, gl, "the picker moved");
      await slide("volume", 30); await slide("speed", 1.5);
      if (!(await waitFor(async () => { const s = (await libOf(p)).screens; return s?.all?.volume === 60 && s[s2]?.volume === 30 && s[s2]?.speed === 1.5; }, 3000))) v.push(`saved ${J((await libOf(p)).screens)}`);
      await volumes(60, 30, "30 % on VIRTUAL-2"); await isAt(v, "its own there", "volume", { value: 30, tag: null, back: "Global" });
      await http("POST", `/screens/${s2}`, { volume: 70 }); await clickAt(`${SROW("volume")}.querySelector(".mini.ico")`); await sleep(500);
      await isAt(v, "reset, the screen's own 70 %", "volume", { value: 70, tag: "screen's", back: null }); await volumes(60, 70, "reset"); await http("POST", `/screens/${s2}`, { volume: null }); await slide("volume", 30); await sleep(500);
      // over a reload; it opens on the screen the carousel has
      await load(); await openItem("k2"); await isAt(v, "after a reload, All", "volume", { value: 60, tag: null, back: "Global" });
      await next(); await next(); await sleep(400); if ((await car()).sel === s2) { const c2 = await choice(); if (c2.place !== "VIRTUAL-2" || c2.who !== "Has its own wallpaper") v.push(`the carousel on VIRTUAL-2: ${J(c2)}`); await isAt(v, "the carousel on VIRTUAL-2", "volume", { value: 30, tag: null, back: "Global" }); await isAt(v, "there", "speed", { value: 1.5, tag: null, back: "Global" }); } else v.push("the carousel never came to VIRTUAL-2 — proved nothing");
      // a screen gone with values stays in the picker
      await unplug("VIRTUAL-2"); await waitFor(async () => !(await setup(s2)).connected, 3000); await sleep(500);
      try { const c3 = await choice(); if (c3?.place !== "All screens") v.push(`VIRTUAL-2 unplugged: ${J(c3)}`); await pickPlace("VIRTUAL-2"); const c4 = await choice(); if (c4.who !== "Not connected now") v.push(`it picked: ${J(c4)}`); await isAt(v, "it unplugged", "volume", { value: 30, tag: null, back: "Global" }); }
      finally { await plug("VIRTUAL-2"); await waitFor(async () => (await setup(s2)).connected, 5000); }
      return v;
    });

    await cell("screens:item:reset", async () => {
      const v = []; const { s2, p, gl } = await bothK2();
      try {
        await http("POST", `/screens/${s2}`, { volume: 70, speed: 1.5 }); if (!(await gainIs("VIRTUAL-2", 70))) return [`VIRTUAL-2 never went to its own 70 % (${await gain("VIRTUAL-2")} dB): proved nothing`];
        const speed = async () => (await ctl.call("get", { path: `${(await shown())["VIRTUAL-2"].src}.speed` })).value;
        for (const [r, x] of [["volume", 40], ["speed", 2]]) {
          // dragged and reset at once: a preview of the drag still waits for its turn
          await itemSpy(); await slide(r, x - (r === "volume" ? 1 : 0.1)); await slide(r, x); await js(`${SROW(r)}.querySelector(".mini.ico").click(); return true`); await sleep(1200);
          const out = await sent(); if (!out.some((s) => s[0] === `/library/${r}`) || !out.some((s) => s[0] === "/preview")) return [...v, `${r}: ${J(out)} sent: proved nothing`];
          const it = await libOf(p); if (it.volumeOverride != null || it.speedOverride != null) v.push(`${r} reset: saved ${J([it.volumeOverride, it.speedOverride])}`);
          if (!(await gainIs("VIRTUAL-1", gl)) || !(await gainIs("VIRTUAL-2", 70))) v.push(`${r} reset: ${await gain("VIRTUAL-1")} / ${await gain("VIRTUAL-2")} dB (want ${gl} % / its own 70 %)`);
          if (Math.abs((await speed()) - 1.5) > 0.001) v.push(`${r} reset: VIRTUAL-2 at ${await speed()}× (want its own 1.5×)`);
        }
      } finally { await http("POST", `/screens/${s2}`, { volume: null, speed: null }); }
      return v;
    });

    await cell("screens:item:undo", async () => {
      const v = []; const { s2, p } = await bothK2(); await choose(1); await slide("volume", 60); await pickPlace("VIRTUAL-2"); await slide("volume", 30);
      // straight after a drag: what was just set is kept
      await choose(0);
      const it = await libOf(p); if (it.screens !== null || it.volumeOverride !== 60) v.push(`the same everywhere: ${J([it.volumeOverride, it.screens])} (want All's 60)`);
      if (!(await gainIs("VIRTUAL-2", 60))) v.push(`VIRTUAL-2 plays at ${await gain("VIRTUAL-2")} dB (want 60 %)`);
      await isAt(v, "the same everywhere", "volume", { value: 60, tag: null, back: "Global" });
      if (await js(`return !!document.querySelector(".modal, .confirm")`)) v.push("it asked in a dialog");
      await clickAt(`document.querySelector(".topbar [aria-label=Undo]")`);
      if (!(await waitFor(async () => (await libOf(p)).screens?.[s2]?.volume === 30, 3000))) v.push(`Undo: ${J((await libOf(p)).screens)} (want VIRTUAL-2's 30 back)`);
      if (!(await waitFor(async () => (await choice()).on, 2000)) || !(await gainIs("VIRTUAL-2", 30))) v.push(`Undo: the sidebar ${J(await choice())}, VIRTUAL-2 at ${await gain("VIRTUAL-2")} dB`);
      return v;
    });

    await cell("screens:item:props", async () => {
      const v = [], p = SC[1]; if (!p) return ["no scene here — proved nothing"];
      const pj = path.join(p, "project.json"), pj0 = fs.readFileSync(pj, "utf8"), j = JSON.parse(pj0);
      j.general = { ...(j.general || {}), properties: { spin: { order: 1, text: "Spin", type: "slider", value: 2, min: 0, max: 10, fraction: false }, rings: { order: 2, text: "Show rings", type: "bool", value: false } } };
      fs.writeFileSync(pj + ".pb", J(j)); fs.renameSync(pj + ".pb", pj);
      const spin = () => js(`const r = document.querySelector('${SIDE} [data-scene-prop="spin"]'); return r && { value: +r.querySelector("input").value, back: r.querySelector(".mini")?.textContent.trim() ?? null }`);
      const spinTo = (n) => js(`const i = document.querySelector('${SIDE} [data-scene-prop="spin"] input'); Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value").set.call(i, ${J(String(n))}); i.dispatchEvent(new Event("input", { bubbles: true })); return true`);
      const saved = async (id) => (await http("GET", `/library/scene-props?path=${encodeURIComponent(p)}&place=${id}`)).json.props?.find((x) => x.name === "spin")?.value;
      try {
        await http("POST", "/library/per-screen", { path: p, on: false }); await http("POST", "/library/scene-props", { path: p, reset: true });
        const { s2 } = await two(true); await openItem((await libOf(p)).title); if (!(await waitFor(spin, 3000))) return ["no Scene properties — proved nothing"];
        await spinTo(4); await choose(1); if ((await spin()).value !== 4) v.push(`set per screen: spin ${J(await spin())} (want the 4 just set)`);
        // the section stays through the picker's move: never gone, never faded, nothing below it moves
        await js(`window.__sec = []; const t0 = performance.now(); const f = () => { const s = document.querySelector('${SIDE} [data-scene-props]'); window.__sec.push(s ? [Math.round(s.offsetHeight), +getComputedStyle(s).opacity] : null); if (performance.now() - t0 < 1500) requestAnimationFrame(f); }; f(); return true`);
        await pickPlace("VIRTUAL-2"); await sleep(1200);
        const sec = await js(`return window.__sec`); if (sec.some((x) => !x || x[0] !== sec[0][0] || x[1] < 1)) v.push(`the picker's move moved the section: ${J([...new Set(sec.map((x) => J(x)))])}`);
        if (J(await spin()) !== J({ value: 4, back: null })) v.push(`VIRTUAL-2 at first: ${J(await spin())} (want the wallpaper's 4)`);
        // moved on inside the 250 ms before it is saved: it is VIRTUAL-2's
        await spinTo(7); await pickPlace("All screens"); if ((await spin()).value !== 4) v.push(`All: ${J(await spin())} (want 4)`);
        if (!(await waitFor(async () => (await saved(s2)) === 7, 3000)) || (await saved("all")) !== 4) v.push(`saved ${await saved("all")} on All, ${await saved(s2)} on VIRTUAL-2 (want 4, 7)`);
        await pickPlace("VIRTUAL-2"); if (J(await spin()) !== J({ value: 7, back: "Wallpaper's" })) v.push(`VIRTUAL-2: ${J(await spin())}`);
        await clickAt(`document.querySelector('${SIDE} [data-scene-prop="spin"] .mini')`); if (!(await waitFor(async () => J(await spin()) === J({ value: 4, back: null }), 2000)) || (await saved(s2)) !== 4) v.push(`reset there: ${J(await spin())} (want the wallpaper's 4)`);
      } finally {
        await http("POST", "/library/per-screen", { path: p, on: false }); await http("POST", "/library/scene-props", { path: p, reset: true });
        fs.writeFileSync(pj + ".pb", pj0); fs.renameSync(pj + ".pb", pj);
      }
      return v;
    });

    // the choice's rows, motion on and off: what sits below glides into the picker's room and out of it, or takes its place at once
    await cell("screens:item:motion", async () => {
      const v = [];
      const run = (i) => js(`const out = [], sel = ${J(SIDE)}, t0 = performance.now();
        const read = () => { const q = (r) => document.querySelector(sel + ' [data-side-row="' + r + '"]'), pl = q("place"), vo = q("volume"), sec = vo.closest(".side-sec"), nx = sec.nextElementSibling;
          out.push({ t: Math.round(performance.now() - t0), op: pl ? +(+getComputedStyle(pl).opacity).toFixed(2) : null, vol: +(vo.getBoundingClientRect().top - sec.getBoundingClientRect().top).toFixed(1), next: nx ? +(nx.getBoundingClientRect().top - sec.getBoundingClientRect().top).toFixed(1) : null, w: +getComputedStyle(vo).opacity }); };
        read(); ${SROW("perScreen")}.querySelectorAll(".seg-opt")[${i}].click(); // where it stood: motion off, the first frame has the new place already
        await new Promise((res) => { const f = () => { read(); if (performance.now() - t0 < 1500) requestAnimationFrame(f); else res(); }; requestAnimationFrame(f); }); return out`);
      try {
        for (const on of [true, false]) {
          await http("POST", "/settings", { morphs: on, glows: on, liveWallpaperBehindAllTabs: !on }); await bothK2(); const M = on ? "motion on" : "motion off";
          for (const [i, what] of [[1, "on"], [0, "off"]]) {
            const r = run(i); await sleep(230); await shot(`item-${on ? "on" : "off"}-${what}-mid`, 900); const fr = await r, a = fr[0], b = fr.at(-1);
            if ((b.op === null) !== (i === 0) || Math.abs(a.vol - b.vol) < 20) { v.push(`${M}, ${what}: the row ${J([a, b])}`); continue; }
            if (!fr.some((f) => f.op > 0.05 && f.op < 0.95)) v.push(`${M}, ${what}: the picker never fades`);
            for (const k of ["vol", "next"]) if (a[k] != null) { const lo = Math.min(a[k], b[k]) + 3, hi = Math.max(a[k], b[k]) - 3, mid = fr.filter((f) => f[k] > lo && f[k] < hi).length;
              if (on && mid < 4) v.push(`${M}, ${what}: ${k} jumps ${a[k]} → ${b[k]} (${mid} frames between)`); if (!on && mid) v.push(`${M}, ${what}: ${k} travels (${mid} frames between)`); }
            await sleep(300); await shot(`item-${on ? "on" : "off"}-${what}`, 900);
          }
        }
        // the choice and the picker's row in every look, wide and narrow: on one line, nothing cut
        for (const [morphs, glows, live] of [[true, true, false], [false, true, true], [true, false, true], [false, false, false]]) {
          await http("POST", "/settings", { morphs, glows, liveWallpaperBehindAllTabs: live }); await bothK2(); await choose(1);
          const look = await js(`const c = (n) => !!document.querySelector("." + n); return [!c("no-motion"), !c("no-glow"), c("bg-live")]`);
          if (J(look) !== J([morphs, glows, live])) v.push(`the look [motion, glow, over the wallpaper] is ${J(look)}, not ${J([morphs, glows, live])}`);
          for (const [w, h] of [[1400, 900], [800, 700]]) {
            win.setContentSize(w, h); await sleep(900);
            const cut = await js(`document.querySelector('${SIDE} [data-side-row="speed"]').scrollIntoView({ block: "nearest" });
              return [...document.querySelectorAll('${SIDE} [data-side-row="perScreen"] .seg-opt, ${SIDE} [data-side-row="place"] *')].filter((e) => e.scrollWidth > e.clientWidth + 1 && getComputedStyle(e).display !== "inline").map((e) => e.className + ": " + e.textContent.slice(0, 30))`);
            if (cut.length) v.push(`${w} px, ${J({ morphs, glows, live })}: cut: ${J(cut)}`);
            await sleep(200); await shot(`item-${w}-m${+morphs}g${+glows}l${+live}`, h);
          }
          win.setContentSize(1400, 900);
        }
      } finally { win.setContentSize(1400, 900); await http("POST", "/settings", { morphs: true, glows: true, liveWallpaperBehindAllTabs: false }); await http("POST", "/library/per-screen", { path: pathOf("k2"), on: false }); }
      return v;
    });

    await cell("screens:pop:look", async () => {
      const v = [];
      try {
        for (const live of [false, true]) {
          await http("POST", "/settings", { liveWallpaperBehindAllTabs: live, allowScenes: true });
          const { s2 } = await two(true); await http("POST", `/screens/${s2}`, { volume: 40, fpsCap: 30, sceneFps: 60 }); await pick(s2);
          // per frame through the open: it drops out of the chip as it fades in
          const fr = await js(`const out = [], t0 = performance.now(); document.querySelector(".screen-car-chip").click();
            await new Promise((res) => { const f = () => { const e = document.querySelector(".screen-pop"); if (e) { const c = getComputedStyle(e); out.push([+(+c.opacity).toFixed(3), c.transform === "none" ? 0 : +new DOMMatrix(c.transform).m42.toFixed(2)]); } if (performance.now() - t0 < 450) requestAnimationFrame(f); else res(); }; requestAnimationFrame(f); }); return out`);
          if (!fr.some((x) => x[0] > 0.05 && x[0] < 0.95) || !fr.some((x) => x[1] < -1) || fr.at(-1)?.[0] !== 1 || fr.at(-1)?.[1] !== 0) v.push(`it doesn't drop in and come to rest: ${J(fr.slice(0, 5))} … ${J(fr.at(-1))}`);
          const l = await js(`const p = document.querySelector(${J(POP)}), rows = [...p.querySelectorAll(".srow")].map((r) => { const b = r.getBoundingClientRect(), c = r.querySelector(".sctl").lastElementChild.getBoundingClientRect(), n = r.querySelector(".slabel").getBoundingClientRect(); return { r: r.dataset.sideRow, h: Math.round(b.height), left: Math.round(n.left), right: Math.round(c.right), over: Math.round(r.scrollWidth - r.clientWidth) }; });
            const c = getComputedStyle(p); return { rows, bg: c.backgroundColor, sliders: [...p.querySelectorAll("input[type=range]")].map((i) => Math.round(i.getBoundingClientRect().left)) }`);
          for (const k of ["left", "right"]) if (new Set(l.rows.map((x) => x[k])).size !== 1) v.push(`the rows' ${k} edges: ${J(l.rows.map((x) => [x.r, x[k]]))}`);
          if (l.rows.some((x) => x.h < 52 || x.h > 56 || x.over > 0)) v.push(`the rows' heights: ${J(l.rows.map((x) => [x.r, x.h, x.over]))} (want 52–56 each, nothing cut)`);
          if (new Set(l.sliders).size !== 1) v.push(`the sliders start at ${J(l.sliders)}`);
          if (live && !/\/ 0\.\d+\)|rgba\(.*, 0\.\d+\)/.test(l.bg)) v.push(`bg-live: its fill is not translucent: ${l.bg}`);
          await shot(`pop-one${live ? "-bglive" : ""}`, 640); await closePop(); await openPop("all"); await shot(`pop-all${live ? "-bglive" : ""}`, 640);
        }
        await closePop(); await openPop(await idOf("VIRTUAL-2")); win.setContentSize(800, 800); await sleep(500);
        const w = await js(`const p = document.querySelector(${J(POP)}).getBoundingClientRect(), s = document.querySelector(".screen-pop-scroll"); return { in: p.left >= 0 && p.right <= innerWidth && p.bottom <= innerHeight, cut: s.scrollHeight - s.clientHeight, wide: s.scrollWidth - s.clientWidth }`);
        if (!w.in || w.cut > 0 || w.wide > 0) v.push(`800 × 800: ${J(w)} (want every row inside, nothing to scroll)`);
        // a small window: it stays inside and scrolls
        win.setContentSize(800, 420); await sleep(500);
        const b = await js(`const p = document.querySelector(${J(POP)}).getBoundingClientRect(), s = document.querySelector(".screen-pop-scroll"); return { in: p.left >= 0 && p.right <= innerWidth && p.bottom <= innerHeight, scrolls: s.scrollHeight > s.clientHeight }`);
        if (!b.in || !b.scrolls) v.push(`800 × 420: ${J(b)} (want it inside, scrolling)`);
      } finally { win.setContentSize(1400, 900); await http("POST", "/settings", { liveWallpaperBehindAllTabs: false, allowScenes: false }); await two(); }
      return v;
    });

    // ---- one picture across the screens (ScreenSpan.cs): what each output draws ----
    const { nativeImage } = require("electron");
    let shots = 0;
    // an output's own picture: [r, g, b] at a pixel
    const drawn = async (name) => { const f = path.join(OUT, `span-${process.pid}-${++shots}.png`); await ctl.call("capture", { target: `out:${name}`, path: f });
      const img = nativeImage.createFromPath(f), { width: w } = img.getSize(), b = img.toBitmap(); fs.unlinkSync(f);
      return (x, y) => { const i = (Math.round(y) * w + Math.round(x)) * 4; return [b[i + 2], b[i + 1], b[i]]; }; };
    const like = (a, b) => a.every((n, i) => Math.abs(n - b[i]) <= 24);
    // k2 (SMPTE bars, seven of them upright) whole on VIRTUAL-1 first: the picture itself, by its own width and height
    const barsOn = async () => { await http("POST", "/apply", { path: pathOf("k2") });
      if (!(await waitFor(async () => { const s = await shown(); return !s.switching && OUTPUTS.every(([n]) => base(s[n].path) === base(pathOf("k2"))); }, 9000, 100))) throw new Error(`k2 never came on both: ${J(await shown())}`);
      const at = await drawn("VIRTUAL-1"), pic = (u, w) => at(u * 640, w * 360);
      if (new Set([1, 3, 5, 7, 9, 11, 13].map((k) => pic(k / 14, .3).join())).size !== 7) throw new Error("the picture's seven bars aren't seven colours — proved nothing");
      return pic; };
    const ONE = [0, 0, 1, 1]; // the part [x, y, w, h] of the canvas it is, in 0–1
    // what differs between what VIRTUAL-1 / -2 draw and their parts of the picture filling a canvas `cw` × `ch`, at each bar's middle
    const wrong = async (pic, parts, cw, ch) => { const v = []; for (const [i, [name, w, h]] of OUTPUTS.entries()) { const at = await drawn(name), [px, py, pw, ph] = parts[i];
      const [aw, ah] = parts[i] === ONE ? [w, h] : [cw, ch], k = Math.max(aw / 16, ah / 9), sw = aw / (16 * k), sh = ah / (9 * k); // the cropped share seen
      let n = 0; for (let b = 0; b < 7; b++) { const u = (b + .5) / 7, x = ((u - (1 - sw) / 2) / sw - px) / pw; if (x < .03 || x > .97) continue; n++;
        const y = .3, wy = (1 - sh) / 2 + sh * (py + ph * y); if (wy > .62) throw new Error("below the bars");
        if (!like(at(x * w, y * h), pic(u, .3))) v.push(`${name} at ${x.toFixed(2)}: ${at(x * w, y * h)} (want bar ${b + 1}, ${pic(u, .3)})`); }
      if (!n) throw new Error(`${name}: none of the bars is in its part — proved nothing`); } return v; };
    const draws = (pic, parts, cw = 1, ch = 1) => waitFor(async () => !(await wrong(pic, parts, cw, ch)).length, 4000, 150);
    const LEFT = [0, 0, 2 / 3, 1], RIGHT = [2 / 3, 0, 1 / 3, .5]; // 640×360 and 320×180 beside it, their tops in line
    const ticked = (on) => js(`const i = ${ROW("span")}?.querySelector("input"); if (!i) return "no such row"; if (i.checked !== ${on}) i.click(); return i.checked`);

    await cell("screens:span:shown", async () => {
      const v = []; const { s1 } = await two();
      await openPop("all");
      const has = await rowsOf(), on = await rowIs("span"), fit = await rowIs("spanFit");
      if (!has.includes("span") || on.value !== false || on.off) v.push(`All's settings: ${J(has)}, the switch ${J(on)} (want it, off)`);
      else if (!fit?.off || !fit.why) v.push(`its fit while it is off: ${J(fit)} (want it resting, with why)`);
      await closePop(); await openPop(s1);
      if ((await rowsOf()).some((r) => r.startsWith("span"))) v.push("one screen's settings have it too");
      await closePop();
      try { await unplug("VIRTUAL-2"); await waitFor(async () => (await car())?.n === 1, 4000); await clickAt(`document.querySelector(".screen-car-chip")`); await sleep(400);
        if (!(await popAt()) || (await rowsOf()).some((r) => r.startsWith("span"))) v.push(`a lone screen's settings: ${J(await popAt())} ${J(await rowsOf())}`); await closePop();
      } finally { await plug("VIRTUAL-2"); await waitFor(async () => (await car())?.n === 3, 5000); }
      return v;
    });

    await cell("screens:span:draws", async () => {
      const v = []; const { s2 } = await two();
      try {
        const pic = await barsOn(), src = (await shown())["VIRTUAL-1"].src;
        if ((await wrong(pic, [ONE, ONE])).length) throw new Error("both outputs didn't show the whole picture first");
        await openPop("all"); const t = await ticked(true); if (t !== true) return [`the switch: ${t}`];
        if (!(await draws(pic, [LEFT, RIGHT], 960, 360))) v.push(`on: ${J(await wrong(pic, [LEFT, RIGHT], 960, 360))}`);
        const s = await shown(); if (s["VIRTUAL-1"].src !== src || s["VIRTUAL-2"].src !== src) v.push(`not the source that played: ${J(s)} (was ${src})`);
        await js(`document.querySelector('[data-map-tile="${s2}"]').focus(); return true`);
        for (let i = 0; i < 12 && (await setup(s2)).x >= 0; i++) { await key("Left"); await sleep(450); }
        const y = (await setup(s2)).y / 360, over = [[1 / 3, 0, 2 / 3, 1], [0, y, 1 / 3, .5]];
        if ((await setup(s2)).x !== -320) v.push(`the arrow keys left it at ${J((await setup(s2)).x)}`);
        else if (!(await draws(pic, over, 960, 360))) v.push(`on the other side: ${J(await wrong(pic, over, 960, 360))}`);
        await clickAt(`[...${ROW("spanFit")}.querySelectorAll("[role=radio]")].find((b) => b.textContent === "Stretch")`); await closePop();
        const kept = await waitFor(async () => { const x = await screens(); return x.span && x.spanFit === "stretch" ? x : null; }, 2000);
        if (!kept) v.push(`closed right after Stretch: ${J(((x) => [x.span, x.spanFit])(await screens()))}`);
        if (!(await waitFor(async () => (await ctl.call("get", { path: "lay:VIRTUAL-2:main.fit" })).value === "stretch", 3000))) v.push("Stretch never reached the player");
        await openPop(s2); const own = await js(`return ${ROW("fit")}?.querySelector('[role=radio][aria-checked="true"]')?.textContent ?? null`); if (own !== "Stretch") v.push(`its own resting Fit row names ${J(own)} (want Stretch)`);
      } finally { await closePop(); await two(); }
      return v;
    });

    await cell("screens:span:leaves", async () => {
      const v = []; const { s2 } = await two();
      try {
        const pic = await barsOn(); await openPop("all"); const t = await ticked(true); await closePop(); if (t !== true) return [`the switch: ${t}`];
        if (!(await draws(pic, [LEFT, RIGHT], 960, 360))) v.push(`on: ${J(await wrong(pic, [LEFT, RIGHT], 960, 360))}`);
        await openPop(s2); const f = await rowIs("fit"); if (!f.off || !/part of one picture/.test(f.why)) v.push(`its Fit while it shows a part: ${J(f)}`);
        await closePop(); await clickAt(cardSel("k1"));
        if (!(await waitFor(async () => base((await shown())["VIRTUAL-2"].path) === base(pathOf("k1")) && (await wrong(pic, [ONE, ONE])).every((x) => x.startsWith("VIRTUAL-2")), 8000, 200))) v.push(`VIRTUAL-2 given k1: ${J(await wrong(pic, [ONE, ONE]))} (want VIRTUAL-1 whole)`);
        if ((await setup(s2)).part) v.push(`VIRTUAL-2 on its own still has a part: ${J((await setup(s2)).part)}`);
        await openPop(s2); if ((await rowIs("fit")).off) v.push("its Fit rests though the screen has its own"); await closePop();
        await openPop("all"); await clickAt(`document.querySelector('${POP} [data-follower="${s2}"] .screen-pop-act')`);
        if (!(await draws(pic, [LEFT, RIGHT], 960, 360))) v.push(`Follow All: ${J(await wrong(pic, [LEFT, RIGHT], 960, 360))}`);
        await ticked(false);
        if (!(await draws(pic, [ONE, ONE]))) v.push(`off: ${J(await wrong(pic, [ONE, ONE]))}`);
      } finally { await closePop(); await two(); }
      return v;
    });

    await cell("screens:span:sceneFps", async () => {
      const v = []; await http("POST", "/settings", { allowScenes: true, sceneFps: 15 }); const { s2 } = await two();
      try {
        await http("POST", `/screens/${s2}`, { sceneFps: 40 }); if (!(await ratesAre(15, 40))) return [`40 of its own first: ${await rates()}`];
        await openPop("all"); const t = await ticked(true); await closePop(); if (t !== true) return [`the switch: ${t}`];
        if (!(await ratesAre(15, 15))) v.push(`one picture: ${await rates()} (want the global on both)`);
        await openPop(s2); const r = await rowIs("sceneFps");
        if (!r?.off || !r.dis || !/part of one picture/.test(r.why) || r.value !== "15") v.push(`its row in the picture: ${J(r)} (want it resting on 15, saying why)`);
        await http("POST", "/screens/all", { span: false });
        if (!(await ratesAre(15, 40)) || !(await waitFor(async () => { const x = await rowIs("sceneFps"); return !x.off && x.value === "40"; }, 2000))) v.push(`off again: ${await rates()}, ${J(await rowIs("sceneFps"))} (want its own 40)`);
      } finally { await closePop(); await http("POST", "/screens/all", { span: false }); await http("POST", "/settings", { allowScenes: false, sceneFps: 15 }); await two(); }
      return v;
    });

    await cell("screens:span:look", async () => {
      const v = [];
      try {
        for (const motion of [true, false]) {
          const M = motion ? "motion on" : "motion off";
          await http("POST", "/settings", { morphs: motion, glows: motion, liveWallpaperBehindAllTabs: !motion });
          const { s1, s2 } = await two(); await barsOn(); await openPop("all"); await sleep(500);
          for (const on of [true, false]) {
            // per frame: the opacity of the newest picture on the map's tiles
            const run = js(`const out = [], t0 = performance.now(), i = ${ROW("span")}?.querySelector("input"); if (!i) return null; i.click();
              await new Promise((res) => { const f = () => { out.push([...document.querySelectorAll("[data-map-tile] .screen-pic.new")].map((e) => +(+getComputedStyle(e).opacity).toFixed(3)));
                if (performance.now() - t0 < 1200) requestAnimationFrame(f); else res(); }; requestAnimationFrame(f); }); return out`);
            if (on) { await sleep(180); await shot(`span-${motion ? "on" : "off"}-mid`, 760); }
            const fr = await run; if (!fr) return ["no such row"];
            if (!fr.some((o) => o.some((x) => x > .03 && x < .97)) || !fr.at(-1).length || fr.at(-1).some((x) => x < .99)) v.push(`${M}, ${on ? "ticked" : "unticked"}: the pictures don't cross-fade and rest: ${J(fr.filter((o, k) => k % 8 === 0).slice(0, 8))}`);
            // where each tile lays the picture: over the canvas when on, over itself when off
            const lie = (q) => js(`return Object.fromEntries([...document.querySelectorAll(${J(q)})].map((t) => { const b = t.getBoundingClientRect(), p = t.querySelector(".screen-pic.new")?.getBoundingClientRect(); return [t.dataset.mapTile ?? t.dataset.tile, p ? [(p.left - b.left) / b.width, (p.top - b.top) / b.height, p.width / b.width, p.height / b.height] : null]; }))`);
            const want = on ? { [s1]: [0, 0, 1.5, 1], [s2]: [-2, 0, 3, 2] } : { [s1]: ONE, [s2]: ONE };
            for (const [place, q] of [["the map", "[data-map-tile]"], ["the carousel", ".screen-car-face:not(.out) .screen-car-tile"]]) { const got = await lie(q);
              for (const s of [s1, s2]) if (!got[s] || got[s].some((x, k) => Math.abs(x - want[s][k]) > .06)) v.push(`${M}, ${on ? "ticked" : "unticked"}, ${place}: ${s} lays it ${J(got[s])} (want ${J(want[s])})`); }
            await shot(`span-${motion ? "on" : "off-bglive"}-${on ? "ticked" : "unticked"}`, 760);
          }
          await closePop();
        }
      } finally { await http("POST", "/settings", { morphs: true, glows: true, liveWallpaperBehindAllTabs: false }); await closePop(); await two(); }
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
            await js(`return await ${BS.only(J(ws))}`); await sleep(600); }
          const r = await js(`const tb = document.querySelector(".topbar");
            const parts = [...tb.querySelectorAll(".tab, .level-pills, .mini:not(.screen-car-arrow), .screen-car, .tsearch, .btn, [data-sortsplit]")].map((e) => { const b = e.getBoundingClientRect();
              return b.width > 0 && !e.parentElement.closest("[data-sortsplit], .tsearch") ? { k: (e.getAttribute("aria-label") ?? e.textContent.trim()).slice(0, 16) || e.className, x: b.left, r: b.right, y: b.top, m: b.top + b.height / 2 } : null; }).filter(Boolean).sort((a, b) => a.x - b.x);
            return { parts, W: innerWidth, h: tb.getBoundingClientRect().height, over: tb.scrollWidth - tb.clientWidth, has: { undo: !!tb.querySelector("[aria-label=Undo]"), stop: !!tb.querySelector("[aria-label^=Stop]"), car: !!tb.querySelector(".screen-car-chip") },
              field: Math.round(tb.querySelector(".tsearch")?.getBoundingClientRect().width ?? 0), chip: Math.round(tb.querySelector(".screen-car")?.getBoundingClientRect().width ?? 0) }`);
          console.log(`        ${pg} ${r.W}: carousel ${r.chip}, field ${r.field}, overflow ${r.over}`);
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
