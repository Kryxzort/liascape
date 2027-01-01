// Layout + motion polish probe — `scripts/test-ui-matrix.sh --probe probe-layout.js` (same hermetic stack as the
// matrix; run it with LIASCAPE_MATRIX_SCREEN=2560x1440 so the wide sizes fit the private Xvfb).
//   resize:<tab>:<w>x<h>  the window at any tiled size / aspect: nothing in the top bar sticks out of the window or
//                         overlaps another top-bar control, the top bar stays a band (≤ 35 % of the height), the search
//                         field keeps a usable width, the page never scrolls sideways, the grid's cards fit its width.
//                         Screenshot per cell: <LIASCAPE_OUT>/layout-<tab>-<w>x<h>.png
//   resize:side:<w>x<h>   the item sidebar fits the window (inside it, close + actions reachable); ≥ 900 px it docks (the grid
//                         ends at its left edge, no card under it), narrower it floats over the page with a scrim
//   dock:hover[:off]      hovering a playlist bar item lifts it most (4 px) and its two neighbours a little (transform
//                         only); "Smooth window animations" off → nothing lifts (the hovered one's glow shows it)
//   look:plFold[:off|:reduced] the playlist bar's fold chevron, clicked: collapsing, the chevron turns, the bar's edge slides
//                         down and the row fades out through in-between frames, the items stay in the document (hidden);
//                         expanding plays it back to where it started. The grid's columns and cards never move, --playlist-bar-h
//                         ends at the bar's height, aria-expanded / the saved setting / locate-playing follow; motion off or
//                         reduced: nothing moves (the chevron turns at once, the edge jumps, the row stays put) and the row
//                         fades out / in through in-between opacity frames. Screenshots plfold-<collapse|expand>-<mid|mode>.png
//   tabs:slide[:off|:reduced] switching tabs slides the active pill (transform) and slides/fades the page in
//                         (transform + opacity); off / prefers-reduced-motion → the pill jumps, the page fades in in place
//                         (opacity only, in-between frames, its box still)
//   motion:switch         flipping "Smooth window animations" off and on, on the Settings page: the page and its sections
//                         neither fade nor move (the switch restarts no appear animation)
//   tabs:keep             the Library page is kept while Browse shows (hidden, its sidebar too, taking no room from Browse's
//                         grid); back on it: the same grid, at the offset it was left at (the same card at the same place),
//                         its selection cleared, its sidebar docked again
//   tabs:browse           Browse (built on each visit) on a stubbed paged Workshop source: back on it, the list it had (no
//                         /browse request) at the offset it was left at, exact from the first frame it paints and in every
//                         frame after, with motion on, off and the item sidebar docked; a notch then glides on from there, →
//                         steps the focus on in view; a search, a filter or another source starts the list at its top, and
//                         a switch away and back keeps it there; a jump to the list's end loads the next pages and stops
//                         once real cards fill the view
//   browse:locate         Browse's locate button (the top bar's crosshair) on the stubbed paged Workshop source, a card deep in
//                         the list right-clicked (its sidebar open) and the grid back at its top: a real click glides the grid
//                         (in-between frames) until that card sits mid-grid, from above and from below, and spotlights it in the
//                         accent (the dim, the edge, three rippling rings, the glow, gone in 1–2 s); hovered, the crosshair
//                         holds a quarter turn and glows; its fill is the Refresh chip's. Screenshots browse-locate-on-*.png
//   browse:locate:noglow  Glow effects off: no glow layer, no hover glow, the hold and the rings stay; bg-live: the siblings'
//                         fill. Screenshots browse-locate-noglow-*.png, browse-locate-bglive.png
//   browse:locate:off|:reduced motion off / prefers-reduced-motion: the grid jumps to the card, the spotlight stands still and
//                         fades in and out (opacity only), ~1.2 s
//   browse:locate:disabled nothing selected: disabled, "No wallpaper selected", no hold on hover, a click does nothing; the
//                         selected card dropped from the list by a search (its sidebar kept): disabled, "The selected
//                         wallpaper isn't in this list"
//   scroll:bound          booted straight into the Library (its items arrive after mount): .lib-scroll carries the smooth
//                         scroll's wheel listener
//   scroll:glide[:browse|:settings] a notched wheel tick (whole-pixel delta, not precise) glides: the page cancels it and
//                         scrollTop keeps moving well after the event, ending ~1.5× the tick's native step (Browse: on the
//                         stubbed paged Workshop source, the matrix's web sources list nothing)
//   scroll:touchpad       a touchpad stream (precise, fractional deltas — one whole 120 mid-gesture) scrolls natively: never
//                         cancelled, lands on the summed deltas within a few frames of the last event, no coast
//   scroll:off[:reduced]  "Smooth window animations" off / prefers-reduced-motion: a notch scrolls natively (not cancelled,
//                         the native step, no long coast)
//   seg:glide:<w>x<h>     the segmented control (the Settings level picker): Basic → Expert, its highlight glides on transform
//                         through in-between frames with a spring's small overshoot and lands centred on Expert at its width;
//                         seg:jump:<w>x<h> / seg:jump:reduced — motion off / reduced motion: it jumps. Screenshots seg-*-midglide.png
//   seg:keys              arrows / Home / End move the choice and the focus, the key is taken, only the checked option is a Tab stop
//   seg:glow              the highlight glows, none under no-glow; the track goes translucent under bg-live
//   look:textShadow       Settings → "Text shadow": applies live and saves; body text, labels and buttons carry the drop
//                         shadow, text on an accent fill none, no-glow keeps it; under bg-live no doubled shadow (no text-shadow
//                         inside bg-live's drop-shadow filters, the sidebar title's pixels the same on and off); the clamped
//                         sidebar title draws it through its clamp; a light theme's crust turns it white; off: gone.
//                         Screenshots look-textShadow-*.png
//   look:textShadowTint   "Text shadow" on coloured text (the playlist bar's PLAYLIST label, the accent headings, the outlined
//                         danger button) over a light and a dark live backdrop: a halo in its own colour hugging the letters,
//                         never the grey offset copy; where the backdrop washes the letters out (contrast < 3) it lifts them
//                         to ≥ 3, always within 80 % of a plain black / white halo, and the pixels round them darken; a light
//                         theme too, the same under no-glow and motion off; off: none. Screenshots
//                         look-textShadowTint-*.png
//   look:vramHold[:off]   the low-VRAM hold's notice leads the now-playing line in the notice look (the --warn edge and glyph,
//                         their glow, none under no-glow, a translucent fill under bg-live, Latte's own --warn): "Low VRAM",
//                         never cut, the glyph alone in a slot too narrow for it (the top bar's height kept), the whole
//                         message the line's tooltip; it rises and fades in, fades out; motion off: it fades in place.
//                         Screenshots look-vramHold-*.png
//   perf:idle             an idle page asks for no frames
//   perf:skeleton         Browse's placeholder cards + the load bar (a /browse that never answers): nothing asks for a main frame
//                         every refresh (≤ SKEL_RECALCS_PER_FRAME main-thread style recalcs per frame the compositor drew);
//                         the shimmer and the load bar sweep with motion on (transform + pixels), stand still with motion off /
//                         reduced motion
//   perf:tabs             on a PERF_N-item library: each real tab click forces no layout from script (an effect / handler
//                         measuring the new page before its frame does); a switch to Library restyles under PERF_STYLED_MAX
//                         elements per element of the document (no whole-page restyle, no animation playing again on the
//                         playlist's ticked cards, which are on screen) and runs no requestAnimationFrame
//                         callback, with a Library card playing that the playlist bar doesn't hold; prints the longest task,
//                         what mounted and what was restyled
//   perf:sidebar          right-click open / switch / Escape close re-render the sidebar, not the grid's cards or the
//                         playlist bar (React's commit hook counts the components that ran), and force no layout
//                         but the grid's own scroll listener's, in the frame that scrolls it
//                         (LIASCAPE_PERF_DUMP=1: every step's trace → <LIASCAPE_OUT>/perf-trace-<n>.json)
//   perf:sidebarKeep      the opening's last look at the clicked card, 200 ms on (hooks/gridKeys.ts keepCardInView), on a page
//                         whose layout is dirty right then: forces no layout, a card the view cut ends whole in it (motion on and
//                         off, and with the grid re-fitting in that very frame), a wheel right after the timer keeps the scroll
//                         where it is, a grid hidden right then leaves no observer behind
//   perf:listChange       on the PERF_N-item library with motion on, a search that drops most cards and its clearing (cards
//                         leave, glide and join: app/ui/src/hooks/usePresence.ts), and the search cleared while its cards
//                         still leave (they turn back), force at most PERF_LIST_FORCED_MAX layouts and style recalcs from
//                         script per change (PERF_LIST_STYLE_MAX style recalcs), however many cards animate
//   perf:plFold           a PERF_N-item playlist: folding and unfolding the playlist bar (real clicks) mount, unmount and
//                         re-render under PERF_FOLD_MAX components (the items stay mounted, hidden) and force no layout;
//                         the row comes back at its scroll offset; prints each click's longest task
//   perf:dockRepaint      on a heavy Library (long playlist, autoplaying video thumbnails, live wallpaper, a playing card) a
//                         dock sweep doesn't repaint the whole playlist bar every frame, and its items stack exactly as they
//                         magnify; prints the layer tree (element + Chromium's compositing reasons) and what repainted most
//   perf:barFar           a PERF_N-item playlist: only the bar's items within a view of the row's view are asked where they are
//                         in each frame of any scroll (the rest: content-visibility hidden), at its start, middle and end; the
//                         ones on screen play, none off it does; while Tab moves the focus none is skipped for good
//   perf:barFarGlide      …and no item on screen is empty for a frame through the glide to the playing item or a drag past the
//                         row's edge to a place that was off screen, which lands and is saved there
//   perf:gridScroll[:browse] the Library's (Browse's) grid scrolls on the compositor: its scroller is composited
//                         (OverflowScrolling, Chromium's own reason) while a wheel notch glides it; prints the reasons, the
//                         frames the glide moved and the grid's repaints
//   perf:browseCards      a Browse card renders when what it shows changes, not at each report of where it is: on a stubbed
//                         Workshop list (gif previews), a scroll down and back over cards whose stills are in renders none
//                         of them (≤ BR_SCROLL_RENDERS_MAX), and a hover that mounts a card's gif renders it at most
//                         BR_HOVER_RENDERS_MAX times (the hover, the gif); prints both counts
//   perf:glideHold        while a fast wheel glide moves the Library (autoplaying previews, the pointer resting on a card) no
//                         preview <video> mounts or drops and no card takes the pointer; a press stops the glide and reaches
//                         nothing; once it slows every card on screen plays (components/fastScroll.ts)
//   perf:glideHold:native the same hold for a native scroll (a touchpad's fractional precise wheel events, no glide): a slow
//                         one still mounts the previews of the cards that pass, a fast one mounts / drops none and hovers no
//                         card (the scroller carries .glide-fast), and the hold lets go once it stops
//   perf:restControls     a Library card at rest (its preview playing) paints none of its hover-only controls (the trash, an
//                         unticked playlist toggle, the empty-download badge); a hover still fades the trash in and a leave out
//   perf:restControlsTab  Tab from a card's picture reaches its playlist toggle, then its trash, each shown as on hover; a
//                         press ends the tabbing and they are unpainted again
//   grid:boot[:wide]      booted straight into a Square (1:1) / widescreen (16:9) Library (its items and the settings arrive
//                         after mount): the column fit binds (the grid has a fitted --cols, a resize refits it) and the first
//                         column count painted with cards is the final one (no stylesheet default, no other aspect's fit first)
//   grid:panel:<w>x<h>    1920×1080 / 1100×700: opening the docked item sidebar changes the column count, not the card size
//                         (within 5 %, or the closest column count's where none is), no edge gap wider than the grid's gap;
//                         closing it restores the grid
// Exit 1 on any FAIL. LIASCAPE_ONLY = a regex over the cell names.
const { app, BrowserWindow } = require("electron");
const { listing } = require("./cell-list");
const { cellGate } = require("./thermal-gate"); // each cell waits while the system SSD is hot (test-ui-matrix.sh). Guard: scripts/test-lock-thermal.sh
const fs = require("fs");
const path = require("path");

const E = process.env;
const U = E.LIASCAPE_URL;
const { withToken, authHeaders } = require("./api-auth"); // the backend's API token (.claude/rules/backend/api.md § Security)
const MO = require("./motion-off"); // motion off: only opacity changes, nothing moves, appear / leave fade
const K = JSON.parse(E.LIASCAPE_CLIPS);
const OUT = E.LIASCAPE_OUT;
const { warnReads } = require("./warn-contrast"); // every warning readable in every theme
const ONLY = require("./cell-filter")(E); // --only, and on a parallel stack its share of the cells (cell-filter.js)
const BS = require("./browse-source"); // Browse's sources: the /browse/many shim over this probe's /browse stub, only(name)
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
app.setPath("userData", path.join(OUT, "electron-user-data"));

async function http(method, p, body) {
  const r = await fetch(U + p, { method, headers: authHeaders({ "Content-Type": "application/json" }), body: body === undefined ? undefined : JSON.stringify(body) });
  let json = null; try { json = await r.json(); } catch { /* empty */ }
  return { status: r.status, json };
}
const post = (p, b = {}) => http("POST", p, b);
async function setSettings(patch) { const s0 = (await http("GET", "/settings")).json; await post("/settings", { ...s0, ...patch }); }
// "Smooth window animations" through its own Settings row (a /settings POST from here doesn't reach the open page's store)
async function setMotion(on) {
  // (Settings is a lazy chunk: a first visit can take seconds to mount)
  await page(`m.byText(".tab", "Settings").click(); await m.sleep(700);
    const find = () => [...document.querySelectorAll(".srow")].find((r) => r.querySelector(".slabel")?.textContent.includes("Smooth window animations"));
    for (let w = 0; w < 8000 && !find(); w += 100) await m.sleep(100);
    const row = find();
    if (!row) throw new Error("no Smooth window animations row");
    const cb = row.querySelector("input[type=checkbox]"); if (cb.checked !== ${on}) cb.click(); await m.sleep(500);`);
}

let win;
const js = (code) => win.webContents.executeJavaScript(code);
const PAGE = `window.__ly = {
  sleep: (ms) => new Promise((r) => setTimeout(r, ms)),
  byText(sel, text) { return [...document.querySelectorAll(sel)].find((e) => e.textContent.trim() === text); },
  // the Library grid's row the eye is on: the first card whose bottom is below the grid's top edge, and its place
  libAt() { const sc = document.querySelector(".lib-scroll"), top = sc.getBoundingClientRect().y;
    const a = [...sc.querySelectorAll(".card.lib")].find((c) => c.getBoundingClientRect().bottom > top + 1);
    return { id: a?.querySelector("[data-title]")?.dataset.title ?? null, y: a ? a.getBoundingClientRect().y - top : null }; },
  rect(el) { const b = el.getBoundingClientRect(); return { x: b.x, y: b.y, w: b.width, h: b.height, r: b.right, b: b.bottom }; },
  ty(el) { const m = new DOMMatrixReadOnly(getComputedStyle(el).transform === "none" ? undefined : getComputedStyle(el).transform); return m.m42; },
  // the top bar's visible controls (what a user sees and clicks), leaves of its flex rows
  topbarParts() {
    const tb = document.querySelector(".topbar");
    const parts = [...tb.querySelectorAll(".tab, .seg, .mini, .search, .sel, .btn, .status")].filter((e) => { const b = e.getBoundingClientRect(); return b.width > 0 && b.height > 0 && getComputedStyle(e).visibility !== "hidden"; });
    const r = (e) => this.rect(e);
    return { tb: this.rect(tb), parts: parts.map((e) => ({ k: e.className.split(" ")[0] + (e.textContent ? ":" + e.textContent.trim().slice(0, 14) : ""), ...r(e), clipped: e.scrollWidth > e.clientWidth + 1 && !e.classList.contains("status") })) };
  },
}; true`;
const page = (code) => js(`(async () => { const m = window.__ly; ${code} })()`);

const SIZES = [[480, 720], [560, 430], [640, 480], [800, 600], [1100, 700], [1400, 900], [1920, 1080], [2400, 520], [1600, 400]];

async function resize(w, h) {
  win.setContentSize(w, h);
  for (let i = 0; i < 30; i++) { const [cw, ch] = await js(`[innerWidth, innerHeight]`); if (cw === w && ch === h) break; await sleep(50); }
  await sleep(450);
}
async function tab(name) { await page(`m.byText(".tab", ${JSON.stringify(name)}).click();`); await sleep(700); }
async function shot(name) { const img = await win.webContents.capturePage(); const f = path.join(OUT, `${name}.png`); fs.writeFileSync(f, img.toPNG()); return f; }
async function hover(el) { // a real pointer move (hit-tested), centre of the selector's nth match
  const r = await page(`const e = document.querySelectorAll(${JSON.stringify(el.sel)})[${el.i}]; if (!e) return null; const b = e.getBoundingClientRect(); return { x: Math.round(b.x + b.width / 2), y: Math.round(b.y + b.height / 2) };`);
  if (!r) throw new Error(`no ${el.sel}[${el.i}]`);
  win.webContents.sendInputEvent({ type: "mouseMove", x: r.x, y: r.y });
}
// Turned, it waits for the page to follow: the app hears of it a frame later, and a list changed before that glides as with
// motion on while :root.no-motion is still set, which the nightly judge takes for motion with motion off
let reducedOn = false;
async function reducedMotion(on) {
  const d = win.webContents.debugger;
  if (!d.isAttached()) d.attach("1.3");
  await d.sendCommand("Emulation.setEmulatedMedia", { features: [{ name: "prefers-reduced-motion", value: on ? "reduce" : "" }] });
  if (on === reducedOn) return;
  reducedOn = on;
  for (let i = 0; i < 20 && (await js(`document.documentElement.classList.contains("no-motion")`)) !== on; i++) await sleep(50);
}

// ---- perf cells: a library the size of a real one, a React commit counter, a trace per step ----
const PERF_N = 160;           // library items the perf cells add (copies of the 10 s clip)
const PERF_PLAYLIST = 30;     // of them in the playlist bar
const PERF_FACTS_WAIT = 60_000; // ms perfSetup waits for the backend to have read its imports' facts
const PERF_FORCED_MAX = 0;    // layouts forced from script per step
const PERF_LIST_FORCED_MAX = 2; // per list change: usePresence reads the old list in its render and the new one in its commit
const PERF_LIST_STYLE_MAX = 3;  // per list change, the style recalcs those reads and the stopped glides' force (3 measured), never one per card
const PERF_SCRIPT_SHARE_MAX = 0.5; // of the script of a switch that builds a page, the most one task may run
const PERF_BUILD_MOUNTS = 200;     // components mounted by a switch that builds its page (the Library's: ~1,000)
const PERF_KEPT_MOUNTS_MAX = 50;   // components mounted by a switch back to the kept Library page (its sidebar, a status line)
// elements restyled by a switch to Library, per element in the document: the new page and the playlist bar are styled
// about once (their offscreen cards and items are content-visibility skipped); a value written that every element inherits
// (a measured height on .app or :root, a grid re-fit through a wrong height) restyles the page again each time
const PERF_STYLED_MAX = 0.6;
const PERF_RAFS_MAX = 0;      // requestAnimationFrame callbacks on a switch to Library: its motion is CSS, nothing to settle
// components mounted, unmounted or re-rendered by a click on the playlist bar's fold: the bar, its head and what reads the
// settings object the click saves (~70); a component per playlist item (perf:plFold's PERF_N, each item ~4) is far over it
const PERF_FOLD_MAX = 150;
const PERF_SIDE_RENDERS_MAX = 200; // components re-rendered per sidebar step: the sidebar's own few dozen pass, the grid's
                                   // cards (~6 components each, PERF_N of them) don't
const DOCK_PLAYLIST = 45;          // perf:dockRepaint: playlist bar items (most of them scrolled out of the bar's view)
const DOCK_GROW = 8;               // hooks/useDockLift.ts RISE − LIFT: px an item grows at amount 1 (its scale: 1 + DOCK_GROW / height)
const DOCK_BAR_REPAINTS_MAX = 0.75; // perf:dockRepaint: repaints of the whole playlist bar per dock frame: ~1 when every frame
                                    // writes a z-index, ~0.5 when only a change of the items' order does (a sweep reorders them often)
const SKEL_N = 72;            // perf:skeleton: Browse's placeholder cards while more pages are coming (views/Browse.tsx)
const SKEL_WINDOW = 1200;     // perf:skeleton: ms traced
// perf:skeleton: main-thread style recalcs per frame drawn. A main-thread animation anywhere on the page: 1 (each restyling
// every running animation, the 72 shimmers too); composited only: Chromium's own few syncs a second (~0.15 at 60 Hz, less faster)
const SKEL_RECALCS_PER_FRAME = 0.4;
const SKEL_DRAW_EVENT = "ProxyImpl::ScheduledActionDraw"; // perf:skeleton: a frame the renderer's compositor thread drew
const SKEL_GAP = 250;         // perf:skeleton: ms between the two looks at the sweep (≈ a fifth of its 1.2 s period)
const SKEL_PX_MIN = 200;      // perf:skeleton: pixel bytes that must change between them with motion on
// ---- tabs:browse: Browse's list and offset across tab switches, on a stubbed Workshop source ----
const BR_PER_PAGE = 40;       // items per stubbed /browse page
const BR_PAGES = 6;           // pages the stub serves before an empty one (the end of the list)
const BR_LOADED = 160;        // cards loaded (4 pages) before the offset is taken: rows the user scrolled through
const BR_FRAMES = 30;         // frames sampled after the return: none may move the grid
const BR_TOL = 0.5;           // px: the offset and the anchor card's place come back exact (the layout's own resolution)
const BR_MARGIN = 400;        // px: how near the view a placeholder asks for the next page (views/Browse.tsx rootMargin)
const BR_THUMBS = [];
let BR_GIF = null;            // a gif preview for the stub's items when asked (BR_STUB({ gif: true }))
const BR_SCROLL_RENDERS_MAX = 0; // perf:browseCards: card renders while a scroll passes cards whose stills are in
const BR_HOVER_RENDERS_MAX = 2;  // perf:browseCards: card renders for a hover that mounts its gif (the hover, the gif)
function makeBrowseThumbs() {
  if (BR_THUMBS.length) return;
  const d = path.join(E.XDG_CACHE_HOME || path.join(OUT, ".cache"), "liascape", "br-thumbs"); fs.mkdirSync(d, { recursive: true });
  ["0x4c4f9a", "0x1f6f8b", "0x8b3a62", "0x2e7d4f", "0x9a6b2f", "0x5a2e8b"].forEach((c, i) => {
    const f = path.join(d, `t${i}.jpg`);
    require("child_process").execFileSync("ffmpeg", ["-nostdin", "-loglevel", "error", "-y", "-f", "lavfi", "-i", `gradients=size=480x270:c0=${c}:c1=0x101018:seed=${i + 1}`,
      "-frames:v", "1", f], { timeout: 30000 });
    BR_THUMBS.push(f);
  });
  BR_GIF = path.join(path.dirname(BR_THUMBS[0]), "a.gif");
  require("child_process").execFileSync("ffmpeg", ["-nostdin", "-loglevel", "error", "-y", "-f", "lavfi", "-i", "gradients=size=480x270:c0=0x4c4f9a:c1=0x101018:speed=0.05",
    "-frames:v", "6", BR_GIF], { timeout: 30000 });
}
// The page's POST /browse for a Workshop source (it carries `filter`) answered here: BR_PER_PAGE items per page, distinct per
// search + filter (their titles carry both); every /browse request (any source) recorded in window.__br; /detail answered for the item sidebar.
const BR_STUB = (o = {}) => `(() => { window.__br = []; const thumbs = ${JSON.stringify(BR_THUMBS)}, gif = ${JSON.stringify(o.gif ? BR_GIF : null)};
  const f = window.fetch; window.fetch = (u, o) => { const p = String(u).replace(/^https?:\\/\\/[^/]+/, "").split("?")[0];
    const ok = (b) => Promise.resolve(new Response(JSON.stringify(b), { status: 200, headers: { "Content-Type": "application/json" } }));
    if (p === "/browse" && (o?.method || "GET") === "POST") { const b = JSON.parse(o.body);
      window.__br.push({ source: b.source, page: b.page, query: b.query ?? "", inc: b.filter?.include.join(",") ?? null }); if (b.filter) {
      const salt = (b.query ?? "") + "~" + b.filter.include.join(",");
      if (b.page > ${BR_PAGES}) return ok([]);
      return ok(Array.from({ length: ${BR_PER_PAGE} }, (_, i) => { const n = (b.page - 1) * ${BR_PER_PAGE} + i, id = String(7000000 + salt.length * 1000 + n);
        return { title: salt + " " + n, thumbnailUrl: thumbs[n % thumbs.length], animatedThumbnailUrl: gif,
          pageUrl: "https://steamcommunity.com/sharedfiles/filedetails/?id=" + salt.length + "0" + n + "&s=" + encodeURIComponent(salt),
          resolution: "1920 x 1080", isScene: false, workshopId: id, addedAt: null, description: "probe", authorName: "probe",
          fileSizeBytes: 1000, subscriptions: n, favorites: n, views: n, tags: [] }; })); } }
    if (p === "/detail" && (o?.method || "GET") === "POST") { const b = JSON.parse(o.body); if (String(b.result?.pageUrl).includes("steamcommunity")) return ok({ title: b.result.title, previewUrl: b.result.thumbnailUrl, downloadUrl: "" }); }
    return f(u, o); }; })();`;
// where the shown Browse grid is: its offset, the first card whose bottom is below the grid's top edge (the row the eye
// is on) and that card's place in the grid, the cards loaded, the focused card
const BR_AT = `const sc = [...document.querySelectorAll(".app > .scroll:not(.lib-scroll)")].find((e) => e.offsetParent); if (!sc) return null;
  const top = sc.getBoundingClientRect().y, cards = [...sc.querySelectorAll(".card:not(.skel-card)")];
  const a = cards.find((c) => c.getBoundingClientRect().bottom > top + 1);
  return { top: sc.scrollTop, room: sc.scrollHeight - sc.clientHeight, n: cards.length, id: a?.querySelector("[data-title]")?.dataset.title ?? null,
    y: a ? a.getBoundingClientRect().y - top : null, focused: sc.querySelector(".card.focused [data-title]")?.dataset.title ?? null,
    cols: sc.style.getPropertyValue("--cols") };`;
// armed before a click on the Browse tab: the grid's place in the first frame the new page paints (read in a ResizeObserver
// made after the page's own, so after its first-layout work and before that frame's paint), then in each of BR_FRAMES frames
const BR_WATCH = `(() => { window.__brf = null; window.__brs = []; const read = () => { ${BR_AT} };
  const mo = new MutationObserver(() => { const sc = document.querySelector(".app > .scroll:not(.lib-scroll):not(.settings)"); if (!sc) return; mo.disconnect();
    const ro = new ResizeObserver(() => { ro.disconnect(); window.__brf = read(); let k = 0;
      const f = () => { window.__brs.push(read()); if (++k < ${BR_FRAMES}) requestAnimationFrame(f); }; requestAnimationFrame(f); });
    ro.observe(sc); });
  mo.observe(document.querySelector(".app"), { childList: true }); return true; })()`;
// React's DevTools hook, installed before the page's scripts: production react-dom calls onCommitFiberRoot on every commit.
// A fiber object that is still the current one from the last commit was never visited (its subtree neither); a new current
// one with no alternate mounted; with PerformedWork (flag 1) its component ran.
const RC_HOOK = `(() => {
  const C = new Set([0, 1, 11, 14, 15]); const cur = new WeakSet(); window.__rc = { rendered: 0, mounted: 0, unmounted: 0 }; window.__rcWho = {};
  // what re-rendered, named by the class of its first DOM node (production names are minified)
  const who = (f) => { let h = f.child; while (h && typeof h.type !== "string") h = h.child;
    const k = h ? h.type + "." + String(h.memoizedProps?.className ?? "").split(" ")[0] : "?"; window.__rcWho[k] = (window.__rcWho[k] ?? 0) + 1; };
  window.__REACT_DEVTOOLS_GLOBAL_HOOK__ = { supportsFiber: true, renderers: new Map(), inject() { return 1; },
    // called for every fiber of a deleted subtree (react-dom walks it)
    onCommitFiberUnmount(_id, f) { if (C.has(f.tag)) window.__rc.unmounted++; }, onPostCommitFiberRoot() {}, checkDCE() {}, onScheduleFiberRoot() {},
    onCommitFiberRoot(_id, root) {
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
// look:plFold — from a fold click on, each frame: the chevron's turn (deg), the bar's top edge, the row's effective opacity (it and
// its ancestors up to the bar; null = not in the document), the Library grid's --cols and first card's top, the properties
// the bar's subtree animates (CSS transitions and WAAPI)
const FOLD_MS = 1000;
const FOLD_REC = `(() => {
  const ang = (e) => { const t = e ? getComputedStyle(e).transform : "none"; if (!e) return null; if (t === "none") return 0; const m = new DOMMatrixReadOnly(t); return Math.atan2(m.b, m.a) * 180 / Math.PI; };
  const r = window.__pf = { f: [], on: true, stop() { this.on = false; return this.f; } };
  const grab = () => { const bar = document.querySelector(".playlist-bar"), row = bar?.querySelector(".playlist-bar-row"), sc = document.querySelector(".lib-scroll");
    let o = null; if (row) { o = 1; for (let e = row; e && e !== bar.parentElement; e = e.parentElement) o *= +getComputedStyle(e).opacity; if (!row.offsetParent) o = 0; }
    // the fold's own: the bar, its body and the chevron (the head's buttons have hover transitions of their own)
    const fold = (a) => { const t = a.effect?.target; return !!t && (!t.closest(".playlist-bar-head") || !!t.closest(".pl-chev")); };
    const props = bar ? bar.getAnimations({ subtree: true }).filter(fold).flatMap((a) => a.transitionProperty ? [a.transitionProperty]
      : (a.effect?.getKeyframes?.() ?? []).flatMap((k) => Object.keys(k).filter((p) => !["offset", "easing", "composite", "computedOffset"].includes(p)))) : [];
    r.f.push({ chev: ang(bar?.querySelector(".pl-chev")), top: bar?.getBoundingClientRect().top, rowY: row?.offsetParent ? row.getBoundingClientRect().top : null, o, cols: sc?.style.getPropertyValue("--cols") ?? null,
      cardY: sc?.querySelector(".card.lib")?.getBoundingClientRect().top ?? null, props: [...new Set(props)] }); };
  grab();
  const f = () => { if (!r.on) return; grab(); requestAnimationFrame(f); }; requestAnimationFrame(f);
  return true; })()`;
const dbg = () => { const d = win.webContents.debugger; if (!d.isAttached()) d.attach("1.3"); return d; };
// grid:boot — from the document's start, each frame's first look at the Library grid: its element, its card count, the
// --cols the fit wrote on it ("" = none, the stylesheet's default)
const GRID_REC = `(() => {
  const r = window.__gb = { frames: [], on: true, stop() { this.on = false; } }; let id = 0;
  const tick = () => { if (!r.on || r.frames.length > 3000) return;
    const s = document.querySelector(".lib-scroll");
    if (s) { s.__gb ??= ++id; r.frames.push({ el: s.__gb, cards: s.querySelectorAll(".card.lib").length, cols: s.style.getPropertyValue("--cols") }); }
    requestAnimationFrame(tick); };
  requestAnimationFrame(tick);
})();`;
// a grid's first row: the card width, the column count, the gaps between the row's ends and the scroll box's inner edges
// (its padding is one gap), the side margins the docked panels gave it
const GRID_GEO = (sel) => `const s = document.querySelector(${JSON.stringify(sel)}); if (!s) return null;
  const cs = getComputedStyle(s), sb = s.getBoundingClientRect();
  const cards = [...s.querySelectorAll(".grid > .card")].slice(0, 80).filter((c) => c.offsetWidth > 0);
  if (!cards.length) return null;
  const row = cards.filter((c) => Math.abs(c.offsetTop - cards[0].offsetTop) < 2).map((c) => c.getBoundingClientRect());
  const L = sb.left + s.clientLeft, R = L + s.clientWidth;
  return { w: row[0].width, cols: row.length, lgap: row[0].left - L, rgap: R - row[row.length - 1].right,
    gap: parseFloat(cs.getPropertyValue("--gap")) || 14, ml: parseFloat(cs.marginLeft), mr: parseFloat(cs.marginRight),
    cw: s.clientWidth - parseFloat(cs.paddingLeft) - parseFloat(cs.paddingRight) };`;
// card width with a panel open vs without: within GRID_TOL, or — where no whole column count gets that close (a narrow grid:
// 1fr columns, each count's width a step apart) — the closest count's
const GRID_TOL = 0.05;
const gridBest = (g, target) => { let b = Infinity; for (let c = 1; c <= 60; c++) { const w = (g.cw - (c - 1) * g.gap) / c; if (w <= 0) break; b = Math.min(b, Math.abs(w / target - 1)); } return b; };
function gridSame(what, g0, g1) {
  const v = [], d = g1.w / g0.w - 1, best = gridBest(g1, g0.w), tol = Math.max(GRID_TOL, best + 0.002);
  if (tol > GRID_TOL) console.log(`        ${what}: no column count within ±${GRID_TOL * 100} % in a ${g1.cw.toFixed(0)} px grid — the closest is ${(best * 100).toFixed(1)} % off`);
  if (Math.abs(d) > tol) v.push(`${what}: cards ${g0.w.toFixed(1)} → ${g1.w.toFixed(1)} px (${(d * 100).toFixed(1)} %, within ±${(tol * 100).toFixed(1)} %) — ${g0.cols} → ${g1.cols} columns`);
  for (const [g, k] of [[g0, "no panel"], [g1, what]]) {
    if (Math.max(g.lgap, g.rgap) > g.gap + 1) v.push(`${k}: an edge gap of ${Math.max(g.lgap, g.rgap).toFixed(1)} px beside the row (≤ the ${g.gap} px gap)`);
  }
  return v;
}
let perfReady = false;
let perfPaths = []; // perfSetup's items in the order imported: its playlist is the first PERF_PLAYLIST of them, off the Library's screen
async function perfSetup() {
  if (perfReady) return; perfReady = true;
  const dir = path.join(OUT, "perf-lib"); fs.mkdirSync(dir, { recursive: true });
  const src = K[K.length - 1];
  const paths = [];
  for (let i = 0; i < PERF_N; i += 8) {
    paths.push(...(await Promise.all(Array.from({ length: Math.min(8, PERF_N - i) }, async (_, j) => {
      const f = path.join(dir, `p${i + j}.mp4`); fs.copyFileSync(src, f);
      return (await post("/library/import", { path: f, title: `perf ${String(i + j).padStart(3, "0")}` })).json?.videoPath;
    }))));
  }
  perfPaths = paths;
  if (paths.filter(Boolean).length < PERF_N) throw new Error(`perf setup: imported ${paths.filter(Boolean).length} of ${PERF_N}`);
  await post("/playlist/state", { videoPaths: paths.slice(0, PERF_PLAYLIST), settings: null, name: null });
  // a wallpaper applied from the grid plays: the Library shows it, the playlist bar doesn't hold it (perf:tabs)
  const playing = paths[PERF_N - 1];
  await post("/apply", { path: playing });
  for (let i = 0; i < 60 && (await http("GET", "/current")).json?.path !== playing; i++) await sleep(250);
  if ((await http("GET", "/current")).json?.path !== playing) throw new Error("perf setup: the applied library item isn't playing");
  // the imports' facts first (Web/LibraryFactsOps.cs: size on disk, frame size): each saved batch sends library-synced, the
  // page reads the library again, and every card whose item got a fact re-renders, in whatever step runs then
  const facts = async () => {
    const mine = ((await http("GET", "/library")).json ?? []).filter((i) => paths.includes(i.videoPath));
    return { read: mine.filter((i) => i.diskBytes != null && i.resolution != null).length, running: ((await http("GET", "/library/ops")).json?.ops ?? []).find((o) => o.id === "facts") };
  };
  const left = (x) => !listing.on() && (x.read < PERF_N || x.running);
  let f = await facts();
  for (const t0 = Date.now(); left(f) && Date.now() - t0 < PERF_FACTS_WAIT; f = await facts()) await sleep(250);
  if (left(f)) throw new Error(`perf setup: waited ${PERF_FACTS_WAIT / 1000} s for the backend to read its imports' facts: ${f.read} of ${PERF_N} have their size on disk and frame size${f.running ? `, still reading (${f.running.phase} ${f.running.done} of ${f.running.total})` : ""}`);
  const d = dbg(); await d.sendCommand("Page.enable");
  await d.sendCommand("Page.addScriptToEvaluateOnNewDocument", { source: RC_HOOK });
  await win.loadURL(withToken(U + "/"));
  for (let i = 0; i < 100; i++) { if (await js(`document.querySelectorAll('.card.lib').length`) >= PERF_N) break; await sleep(100); }
  await js(PAGE); await sleep(1500);
  if (!(await js(`!!window.__rc && window.__rc.mounted > 0`))) throw new Error("perf setup: the React commit hook saw no commit");
}
async function centreOf(sel, text) {
  return page(`const e = m.byText(${JSON.stringify(sel)}, ${JSON.stringify(text)}); const b = e.getBoundingClientRect(); return { x: Math.round(b.x + b.width / 2), y: Math.round(b.y + b.height / 2) };`);
}
// a press held like a hand holds it (down and up in one batch run in one task: the up's hit test then lays out what the
// down's handler changed, inside the measured task)
async function clickAt({ x, y }, button = "left") {
  win.webContents.sendInputEvent({ type: "mouseDown", x, y, button, clickCount: 1 });
  await sleep(80);
  win.webContents.sendInputEvent({ type: "mouseUp", x, y, button, clickCount: 1 });
}
// Where the Library grid's smooth-scroll listener is in the running bundle, as a trace names a call (1-based). The grid has
// more scroll listeners (the sidebar's place: hooks/useSideMotion.ts), and names and places change with each build: this one
// is the only one that reads both an offset and the event's own time, property names a minifier keeps. It marks the trace too
// whenever the grid is what scrolled: the playlist bar and the other scrollers run the same function.
const GRID_SCROLL_MARK = "probe: the grid scrolled";
async function gridScrollListener() {
  const d = dbg(), objectGroup = "gridScroll";
  await js(`(() => { if (window.__gsm) return; window.__gsm = true;
    addEventListener("scroll", (e) => { if (e.target instanceof Element && e.target.matches(".lib-scroll")) console.timeStamp(${JSON.stringify(GRID_SCROLL_MARK)}); }, { capture: true, passive: true }); })()`);
  const { result } = await d.sendCommand("Runtime.evaluate", { expression: `document.querySelector(".lib-scroll")`, objectGroup });
  if (!result.objectId) throw new Error("no .lib-scroll to find the scroll listener of");
  const scroll = (await d.sendCommand("DOMDebugger.getEventListeners", { objectId: result.objectId })).listeners.filter((l) => l.type === "scroll");
  const found = scroll.filter((l) => [/\.scrollTop\b/, /\.timeStamp\b/].every((re) => re.test(l.handler?.description ?? "")));
  await d.sendCommand("Runtime.releaseObjectGroup", { objectGroup });
  if (found.length !== 1) throw new Error(`${found.length} of the grid's ${scroll.length} scroll listeners look like its smooth scroll's (want 1): the probe can't tell which layouts are its own`);
  return { scriptId: String(found[0].scriptId), line: found[0].lineNumber + 1, column: found[0].columnNumber + 1 };
}
// one step under a trace + the commit counter: the renderer main thread's longest task, its busy time, the layouts that ran
// inside a JS call (forced), and the components React rendered / mounted meanwhile
// `gridScroll`: a layout the Library grid's smooth-scroll listener (hooks/useSmoothScroll.ts onScroll) forces is counted
// apart (`scrollForced`), not in `forced`: see ownScroll below
let perfDumps = 0; // LIASCAPE_PERF_DUMP=1: each step's trace → <LIASCAPE_OUT>/perf-trace-<n>.json (open in DevTools' Performance panel)
async function perfStep(fn, { gridScroll = false } = {}) {
  const d = dbg();
  const own = gridScroll ? await gridScrollListener() : null;
  const evs = [];
  const onMsg = (_e, method, params) => { if (method === "Tracing.dataCollected") evs.push(...params.value); };
  d.on("message", onMsg);
  const rc0 = await js(`(window.__rcWho = {}, { ...window.__rc })`);
  const cats = ["toplevel", "blink", "devtools.timeline", "disabled-by-default-devtools.timeline", "disabled-by-default-devtools.timeline.stack", "v8.execute"];
  if (E.LIASCAPE_PERF_DUMP) cats.push("disabled-by-default-v8.cpu_profiler"); // + JS samples in the dumped trace
  await d.sendCommand("Tracing.start", { traceConfig: { includedCategories: cats }, transferMode: "ReportEvents" });
  await fn();
  const rc1 = await js(`({ ...window.__rc, who: Object.entries(window.__rcWho).sort((a, b) => b[1] - a[1]).slice(0, 6).map(([k, n]) => k + "×" + n).join(", ") })`);
  const done = new Promise((res) => { const h = (_e, m) => { if (m === "Tracing.tracingComplete") { d.removeListener("message", h); res(); } }; d.on("message", h); });
  await d.sendCommand("Tracing.end"); await done; d.removeListener("message", onMsg);
  if (E.LIASCAPE_PERF_DUMP) fs.writeFileSync(path.join(OUT, `perf-trace-${++perfDumps}.json`), JSON.stringify({ traceEvents: evs }));
  const names = {}; for (const e of evs) if (e.name === "thread_name") names[`${e.pid}:${e.tid}`] = e.args.name;
  const runs = {}; for (const e of evs) { const k = `${e.pid}:${e.tid}`; if (names[k] === "CrRendererMain" && e.name === "RunTask" && e.dur) runs[k] = (runs[k] ?? 0) + e.dur; }
  const main = Object.entries(runs).sort((a, b) => b[1] - a[1])[0]?.[0];
  const on = evs.filter((e) => `${e.pid}:${e.tid}` === main && e.ph === "X");
  const tasks = on.filter((e) => e.name === "RunTask");
  // forced = a Layout run from script in the input's task, a timer or a React effect — not in a requestAnimationFrame or
  // ResizeObserver callback: those run inside the frame's own lifecycle (a per-frame aim like gridKeys.ts keepCardInView,
  // a grid re-fit), where a read only does the frame's coming layout early
  const JS = new Set(["FunctionCall", "EventDispatch", "TimerFire", "RunMicrotasks", "v8.callFunction", "EvaluateScript"]);
  const inside = (e, spans) => spans.some((j) => e.ts >= j.ts && e.ts < j.ts + j.dur);
  const jsSpans = on.filter((e) => JS.has(e.name));
  const frameCbs = on.filter((e) => e.name === "FireAnimationFrame" || e.name === "LocalFrameView::NotifyResizeObservers");
  // The grid's own scroll listener reads the scroll offset. The browser dispatches a scroll event in the frame's own steps,
  // right before requestAnimationFrame's callbacks, so its read too only does work the frame is about to do. Left out: the
  // first layout of a dispatch no script made (it lies in no other JS call) on the grid (GRID_SCROLL_MARK), asked for by that
  // very listener and nothing it calls (a stack of one frame, in the call at its place in the bundle)
  const holds = (j, e) => e.ts >= j.ts && e.ts < j.ts + j.dur;
  const marks = own ? evs.filter((e) => e.name === "TimeStamp" && `${e.pid}:${e.tid}` === main && e.args?.data?.message === GRID_SCROLL_MARK) : [];
  const scrolls = own ? on.filter((e) => e.name === "EventDispatch" && e.args?.data?.type === "scroll" && marks.some((m) => holds(e, m))
    && !jsSpans.some((j) => j !== e && j.ts <= e.ts && j.ts + j.dur >= e.ts + e.dur)) : [];
  const ownCalls = own ? on.filter((e) => { const c = e.name === "FunctionCall" && e.args?.data; return c && String(c.scriptId) === own.scriptId && c.lineNumber === own.line && c.columnNumber === own.column; }) : [];
  const ownScroll = new Set(scrolls.map((s) => on.filter((e) => e.name === "Layout" && holds(s, e)).sort((a, b) => a.ts - b.ts)[0])
    .filter((e) => e && e.args?.beginData?.stackTrace?.length === 1 && inside(e, ownCalls)));
  const forced = on.filter((e) => e.name === "Layout" && inside(e, jsSpans) && !inside(e, frameCbs) && !ownScroll.has(e));
  // the style recalcs forced the same way (a computed style read: getComputedStyle(el).opacity), with or without a layout
  const forcedStyle = on.filter((e) => e.name === "UpdateLayoutTree" && inside(e, jsSpans) && !inside(e, frameCbs));
  // script per task: its outermost JS calls (rendering — style, layout, paint — is the browser's, not split by code)
  const top = jsSpans.filter((e) => !jsSpans.some((j) => j !== e && e.ts >= j.ts && e.ts + e.dur <= j.ts + j.dur && (j.ts < e.ts || j.dur > e.dur)));
  const perTask = tasks.map((t) => top.filter((e) => e.ts >= t.ts && e.ts < t.ts + t.dur).reduce((s, e) => s + e.dur, 0) / 1000);
  const script = perTask.reduce((a, b) => a + b, 0), maxScript = Math.max(0, ...perTask);
  // elements the style recalcs visited (an inherited custom property written high up restyles every element under it again)
  // against the document's size; the requestAnimationFrame callbacks that ran
  const recalcs = on.filter((e) => e.name === "UpdateLayoutTree").map((e) => e.args?.elementCount ?? 0);
  const styled = recalcs.reduce((n, c) => n + c, 0);
  const dom = await js(`document.getElementsByTagName("*").length`);
  return { longest: Math.max(0, ...tasks.map((e) => e.dur)) / 1000, busy: tasks.reduce((s, e) => s + e.dur, 0) / 1000,
    script, maxScript, share: script ? maxScript / script : 0, styled, recalcs: recalcs.length, styledMost: Math.max(0, ...recalcs), dom, rafs: on.filter((e) => e.name === "FireAnimationFrame").length,
    scrollForced: ownScroll.size, forced: forced.length, forcedMs: forced.reduce((s, e) => s + e.dur, 0) / 1000, forcedStyle: forcedStyle.length,
    // who forced it: the JS frame that asked (file:line:col of the bundle)
    forcedBy: forced.map((e) => { const f = e.args?.beginData?.stackTrace?.[0]; return f ? `${f.functionName || "?"}@${String(f.url).split("/").pop()}:${f.lineNumber}:${f.columnNumber}` : "?"; }).join(", "),
    rendered: rc1.rendered - rc0.rendered, mounted: rc1.mounted - rc0.mounted, unmounted: rc1.unmounted - rc0.unmounted, who: rc1.who };
}

// Wheel events through Chromium's input pipeline (webContents.sendInputEvent → a real WebMouseWheelEvent) at the scroller's
// left edge (clear of sliders), with scrollTop sampled every frame from 0. Returns the travel, when it last moved (ms after
// the first event), how many frames moved, the measured frame interval, and what the page saw of each event (cancelled?).
async function wheelRun(sel, evs, dur = 2200) {
  const at = await page(`const e = document.querySelector(${JSON.stringify(sel)}); if (!e) return null; e.scrollTop = 0; await m.sleep(300);
    const b = e.getBoundingClientRect(); return { x: Math.round(b.x + 12), y: Math.round(b.y + b.height / 2), room: e.scrollHeight - e.clientHeight };`);
  if (!at) throw new Error(`no ${sel} (tabs ${await js(`[...document.querySelectorAll('.tab')].map((t) => t.textContent + (t.classList.contains('active') ? '*' : '')).join(' ')`)}; scrollers ${await js(`[...document.querySelectorAll('.scroll')].map((e) => e.className).join(' | ')`)})`);
  win.webContents.sendInputEvent({ type: "mouseMove", x: at.x, y: at.y }); await sleep(400);
  await js(`(() => { const el = document.querySelector(${JSON.stringify(sel)}); window.__ws = []; window.__wl = []; const t0 = window.__wt0 = performance.now();
    if (!window.__wlOn) { window.__wlOn = true; addEventListener("wheel", (e) => window.__wl.push({ t: performance.now() - window.__wt0, dp: e.defaultPrevented, dy: e.deltaY, wdy: e.wheelDeltaY, mode: e.deltaMode }), { passive: true }); }
    const tick = () => { const t = performance.now() - t0; window.__ws.push([t, el.scrollTop]); if (t < ${dur}) requestAnimationFrame(tick); }; requestAnimationFrame(tick); })()`);
  await sleep(100);
  for (const [i, ev] of evs.entries()) { win.webContents.sendInputEvent({ type: "mouseWheel", x: at.x, y: at.y, canScroll: true, ...ev }); if (i < evs.length - 1) await sleep(8); }
  await sleep(dur + 200);
  const { s, l } = await js(`({ s: window.__ws, l: window.__wl })`);
  const t0 = l[0]?.t ?? 0;
  let lastMove = 0, moves = 0;
  for (let i = 1; i < s.length; i++) if (s[i][1] !== s[i - 1][1]) { moves++; lastMove = s[i][0] - t0; }
  const dts = s.slice(1).map((x, i) => x[0] - s[i][0]).sort((a, b) => a - b);
  console.log(`        ${sel}: events ${JSON.stringify(l.map((e) => ({ dy: +e.dy.toFixed(2), wdy: e.wdy, mode: e.mode, cancelled: e.dp })))}; travel ${(s.at(-1)[1] - s[0][1]).toFixed(1)} px, ${moves} frames moved, last at ${lastMove.toFixed(0)} ms`);
  return { room: at.room, events: l, travel: s.at(-1)[1] - s[0][1], lastMove, moves, lastEvent: (l.at(-1)?.t ?? 0) - t0, frame: dts[dts.length >> 1] ?? 16.7 };
}

app.whenReady().then(async () => {
  win = new BrowserWindow({ show: true, useContentSize: true, width: 1400, height: 900, webPreferences: { backgroundThrottling: false } });
  const results = [];
  const cell = async (name, fn) => {
    if (listing(name)) return;
    if (ONLY && !ONLY.test(name)) return;
    await cellGate();
    let v;
    try { v = await fn(); } catch (e) { v = [`ERROR ${e.message}`]; }
    results.push({ name, v });
    console.log(`${v.length ? "FAIL" : "PASS"}  ${name}`);
    for (const x of v) console.log(`        - ${x}`);
  };
  try {
    await post("/playlist/state", { videoPaths: K.slice(0, Math.min(K.length, 4)), settings: null, name: null });
    await setSettings({ morphs: true, glows: true });
    await win.loadURL(withToken(U + "/"));
    for (let i = 0; i < 100; i++) { if (await js(`document.querySelectorAll('.tab').length`) >= 3) break; await sleep(100); }
    await js(PAGE); await sleep(800);

    // ---- resize ----
    for (const [w, h] of SIZES) {
      await resize(w, h);
      for (const t of ["Browse", "Library", "Settings"]) {
        await cell(`resize:${t.toLowerCase()}:${w}x${h}`, async () => {
          await tab(t);
          const v = [];
          const { tb, parts } = await page(`return m.topbarParts();`);
          const vw = w, vh = h;
          for (const p of parts) {
            if (p.x < -0.5 || p.r > vw + 0.5) v.push(`top bar ${p.k} sticks out of the ${vw} px window (${p.x.toFixed(0)}–${p.r.toFixed(0)})`);
            if (p.clipped) v.push(`top bar ${p.k} cuts its own text (${p.w.toFixed(0)} px wide)`);
          }
          for (let i = 0; i < parts.length; i++) for (let j = i + 1; j < parts.length; j++) {
            const a = parts[i], b = parts[j];
            const ix = Math.min(a.r, b.r) - Math.max(a.x, b.x), iy = Math.min(a.b, b.b) - Math.max(a.y, b.y);
            if (ix > 1 && iy > 1) v.push(`top bar ${a.k} overlaps ${b.k} (${ix.toFixed(0)}×${iy.toFixed(0)} px)`);
          }
          if (tb.h > 0.35 * vh) v.push(`the top bar takes ${tb.h.toFixed(0)} of ${vh} px`);
          const search = parts.find((p) => p.k.startsWith("search"));
          if (search && search.w < 110) v.push(`the search field is ${search.w.toFixed(0)} px wide`);
          const doc = await js(`({ sw: document.documentElement.scrollWidth, cw: document.documentElement.clientWidth, bw: document.body.scrollWidth })`);
          if (doc.sw > doc.cw + 1 || doc.bw > doc.cw + 1) v.push(`the page scrolls sideways (${doc.sw} / ${doc.bw} > ${doc.cw})`);
          if (t !== "Settings") {
            const g = await page(`const s = document.querySelector(".scroll"); if (!s) return null; const sb = s.getBoundingClientRect();
              const cards = [...s.querySelectorAll(".card")].slice(0, 40).map((c) => c.getBoundingClientRect()).filter((b) => b.width > 0);
              return { sr: sb.right, sl: sb.left, over: cards.filter((b) => b.right > sb.right + 1 || b.left < sb.left - 1).length, n: cards.length, hs: s.scrollWidth > s.clientWidth + 1 };`);
            if (g && (g.over || g.hs)) v.push(`${g.over}/${g.n} cards stick out of the grid${g.hs ? " (it scrolls sideways)" : ""}`);
          } else {
            const st = await page(`const s = document.querySelector(".settings"); if (!s) return null; return { sw: s.scrollWidth, cw: s.clientWidth };`);
            if (st && st.sw > st.cw + 1) v.push(`the settings page scrolls sideways (${st.sw} > ${st.cw})`);
          }
          await shot(`layout-${t.toLowerCase()}-${w}x${h}`);
          return v;
        });
      }
      await cell(`resize:side:${w}x${h}`, async () => {
        await tab("Library");
        // focus the first card without applying it (a right-click)
        await page(`const c = document.querySelector(".card.lib .thumb-wrap"); const r = c.getBoundingClientRect();
          c.dispatchEvent(new MouseEvent("contextmenu", { bubbles: true, cancelable: true, clientX: r.x + 10, clientY: r.y + 10 }));`);
        await sleep(700);
        const r = await page(`const p = document.querySelector(".side-panel"); if (!p) return null; const b = m.rect(p);
          const close = p.querySelector("[data-side-close]"); const cb = close ? m.rect(close) : null;
          const del = m.byText(".side-panel button", "Delete"); del?.scrollIntoView({ block: "nearest" }); const db = del ? m.rect(del) : null;
          const sc = document.querySelector(".scroll"); const sb = sc ? m.rect(sc) : null;
          const cards = [...document.querySelectorAll(".card.lib")].slice(0, 40).map((c) => c.getBoundingClientRect()).filter((x) => x.width > 0);
          const scrimEl = document.querySelector(".side-scrim"), scrimTop = scrimEl && getComputedStyle(scrimEl).display !== "none" ? m.rect(scrimEl).y : null;
          return { b, cb, db, sb, tb: m.rect(document.querySelector(".topbar")), scrimTop, under: cards.filter((x) => x.right > b.x + 1 && x.bottom > b.y && x.top < b.b).length,
            scrim: document.elementFromPoint(Math.max(2, b.x / 2), b.y + 20)?.classList.contains("side-scrim") ?? false,
            doc: document.documentElement.scrollWidth > document.documentElement.clientWidth + 1, W: visualViewport?.width ?? innerWidth, H: visualViewport?.height ?? innerHeight };`);
        const v = [];
        if (!r) return ["no sidebar"];
        // against the page's own viewport: the window manager-less Xvfb window lands a few px off the asked size
        const W = r.W, H = r.H;
        if (r.b.x < -0.5 || r.b.y < -0.5 || r.b.r > W + 1 || r.b.b > H + 1) v.push(`the sidebar (${r.b.x.toFixed(1)},${r.b.y.toFixed(1)} ${r.b.w.toFixed(1)}×${r.b.h.toFixed(1)}) doesn't fit the ${W.toFixed(1)}×${H.toFixed(1)} window`);
        if (!r.cb || r.cb.b > H + 0.5 || r.cb.y < 0 || r.cb.r > W + 0.5) v.push("its close button is out of reach");
        if (!r.db || r.db.b > H + 0.5 || r.db.y < r.b.y - 0.5) v.push("its Delete button can't be scrolled into view");
        if (r.doc) v.push("the page scrolls sideways with the sidebar open");
        // it (and its scrim) start where the top bar ends, at every height the bar wraps to (index.css anchor(--topbar bottom))
        if (Math.abs(r.b.y - r.tb.b) > 0.5) v.push(`the sidebar starts at y ${r.b.y.toFixed(1)}, the top bar ends at ${r.tb.b.toFixed(1)}`);
        if (r.scrimTop !== null && Math.abs(r.scrimTop - r.tb.b) > 0.5) v.push(`the scrim starts at y ${r.scrimTop.toFixed(1)}, the top bar ends at ${r.tb.b.toFixed(1)}`);
        if (W >= 900) {
          if (r.under) v.push(`docked, but ${r.under} cards sit under the sidebar`);
          if (r.sb && r.sb.r > r.b.x + 1) v.push(`docked, but the grid runs under the sidebar (grid right ${r.sb.r.toFixed(0)} > ${r.b.x.toFixed(0)})`);
        } else if (!r.scrim) v.push("narrow window: the page beside the overlay sidebar isn't under its scrim (a click there must close it)");
        await shot(`layout-side-${w}x${h}`);
        await page(`document.querySelector(".side-panel [data-side-close]")?.click();`); await sleep(600);
        return v;
      });
    }
    await resize(1400, 900);

    // ---- dock hover ----
    const dock = async (morphs) => {
      await setMotion(morphs);
      await tab("Library");
      win.webContents.sendInputEvent({ type: "mouseMove", x: 5, y: 5 }); await sleep(300);
      const n = await js(`document.querySelectorAll(".pl-item").length`);
      if (n < 4) return [`only ${n} playlist bar items`];
      await hover({ sel: ".pl-item", i: 1 });
      const mid = await page(`await m.sleep(40); return [...document.querySelectorAll(".pl-item")].map((e) => m.ty(e));`);
      await sleep(400);
      const ty = await page(`return [...document.querySelectorAll(".pl-item")].map((e) => m.ty(e));`);
      const v = [];
      console.log(`        lift ${ty.map((x) => x.toFixed(1)).join(" ")} (40 ms in: ${mid.map((x) => x.toFixed(1)).join(" ")})`);
      if (morphs && !(ty[1] < -2.5)) v.push(`the hovered item lifts ${(-ty[1]).toFixed(1)} px`);
      if (morphs) {
        if (!(ty[0] < -0.4 && ty[2] < -0.4)) v.push(`its neighbours don't lift (${ty[0].toFixed(1)}, ${ty[2].toFixed(1)})`);
        if (!(ty[0] > ty[1] && ty[2] > ty[1])) v.push(`a neighbour lifts as much as the hovered one`);
        if (Math.abs(ty[3]) > 0.4 && ty.length > 3 && Math.abs(ty[3]) >= Math.abs(ty[2])) v.push(`the item two away lifts as much as the neighbour (${ty[3].toFixed(1)})`);
      } else {
        // nothing moves: no item lifts, at 40 ms or after; the hovered one's glow says which one
        const moved = [...mid, ...ty].filter((y) => Math.abs(y) > 0.1);
        if (moved.length) v.push(`animations off but items move (hovered ${mid[1].toFixed(1)} → ${ty[1].toFixed(1)} px, neighbours ${ty[0].toFixed(1)}, ${ty[2].toFixed(1)})`);
        if (!(await js(`!!document.querySelector(".pl-hover-glow")`))) v.push("animations off: the hovered item has no glow (nothing shows which one)");
      }
      const props = await js(`getComputedStyle(document.querySelector(".pl-item")).transitionProperty`);
      if (/\b(top|margin|height|width|left)\b/.test(props)) v.push(`the lift transitions a layout property (${props})`);
      await shot(`dock-hover${morphs ? "" : "-off"}`);
      win.webContents.sendInputEvent({ type: "mouseMove", x: 5, y: 5 }); await sleep(300);
      return v;
    };
    await cell("dock:hover", () => dock(true));
    await cell("dock:hover:off", () => dock(false));
    await setMotion(true);

    // ---- the playlist bar's fold ----
    // A real click on the fold chevron, then every frame for FOLD_MS: the chevron's turn, the bar's top edge on screen, the
    // row's effective opacity, place and whether it shows, the Library grid's --cols and its first card's top, and what the
    // bar animates. Collapse, then expand.
    const fold = async (mode) => {
      const v = [];
      await setMotion(mode !== "off"); await reducedMotion(mode === "reduced"); await sleep(300);
      await tab("Library");
      win.webContents.sendInputEvent({ type: "mouseMove", x: 5, y: 5 });
      await page(`document.querySelector(".lib-scroll").scrollTop = 0;
        if (document.querySelector(".pl-fold")?.getAttribute("aria-expanded") === "false") { document.querySelector(".pl-fold").click(); await m.sleep(900); }`);
      const n0 = await js(`document.querySelectorAll(".pl-item").length`);
      if (n0 < 2) return [`only ${n0} playlist bar items — proved nothing`];
      const runs = {};
      for (const dir of ["collapse", "expand"]) {
        // the pointer gets to the chevron first (the fold moves the bar's head, so it is found again each time)
        const chev = await page(`const b = document.querySelector(".pl-fold").getBoundingClientRect(); return { x: Math.round(b.x + b.width / 2), y: Math.round(b.y + b.height / 2) };`);
        win.webContents.sendInputEvent({ type: "mouseMove", x: chev.x, y: chev.y }); await sleep(400);
        await js(FOLD_REC);
        await clickAt(chev);
        // mid-animation: the slide, or with motion off mid-fade
        await sleep(mode === "on" ? (dir === "collapse" ? 120 : 200) : 50);
        await shot(`plfold-${dir}-mid${mode === "on" ? "" : `-${mode}`}`);
        await sleep(FOLD_MS);
        const f = await js(`window.__pf.stop()`);
        const end = await page(`const bar = document.querySelector(".playlist-bar"), row = bar.querySelector(".playlist-bar-row"), b = document.querySelector(".pl-fold");
          return { items: document.querySelectorAll(".pl-item").length, rowKept: !!row, rowShown: !!row?.offsetParent, exp: b.getAttribute("aria-expanded"),
            locate: !!bar.querySelector('[data-go-playing="bar"]')?.disabled, barH: bar.offsetHeight,
            varH: parseFloat(getComputedStyle(document.documentElement).getPropertyValue("--playlist-bar-h")) };`);
        const saved = (await http("GET", "/settings")).json?.isPlaylistBarCollapsed;
        runs[dir] = { f, end, saved };
        await shot(`plfold-${dir}-${mode}`);
      }
      for (const [dir, { f, end, saved }] of Object.entries(runs)) {
        const want = dir === "collapse";
        if (f.length < 3) { v.push(`${dir}: only ${f.length} frames sampled — proved nothing`); continue; }
        const a = f[0], z = f[f.length - 1], fr = f.slice(1);
        const moving = (k) => fr.filter((x) => x[k] != null && a[k] != null && z[k] != null && Math.abs(x[k] - a[k]) > 1 && Math.abs(x[k] - z[k]) > 1).length;
        const fading = fr.filter((x) => x.o != null && x.o > 0.05 && x.o < 0.95).length;
        const cols = [...new Set(f.map((x) => x.cols))], dy = Math.max(...f.map((x) => Math.abs((x.cardY ?? 0) - (a.cardY ?? 0))));
        const props = [...new Set(f.flatMap((x) => x.props))];
        console.log(`        ${mode} ${dir}: chevron ${a.chev?.toFixed(0)}° → ${z.chev?.toFixed(0)}° (${moving("chev")} frames turning), bar top ${a.top?.toFixed(1)} → ${z.top?.toFixed(1)} px (${moving("top")} moving),`
          + ` row opacity ${fr.map((x) => x.o == null ? "-" : x.o.toFixed(2)).slice(0, 14).join(" ")}… (${fading} fading); ${f.length} frames; --cols ${cols.join("→")}, first card moved ${dy.toFixed(1)} px;`
          + ` animates [${props.join(", ")}]; end: ${end.items} items, row ${end.rowKept ? (end.rowShown ? "shown" : "hidden") : "gone"}, aria-expanded ${end.exp}, saved ${saved}, bar ${end.barH} px / --playlist-bar-h ${end.varH}`);
        // what must hold with motion on, off and reduced
        if (Math.abs(Math.abs(z.chev) - (want ? 90 : 0)) > 2) v.push(`${dir}: the chevron ends at ${z.chev?.toFixed(1)}° (${want ? "−90" : "0"})`);
        if (end.exp !== String(!want)) v.push(`${dir}: aria-expanded is ${end.exp}`);
        if (saved !== want) v.push(`${dir}: the setting saved isPlaylistBarCollapsed = ${saved}`);
        if (want && !end.locate) v.push("collapsed: locate-playing isn't disabled");
        if (end.items !== n0) v.push(`${dir}: ${end.items} playlist items in the document after it (${n0}): ${want ? "the collapse unmounted them" : "they were built again"}`);
        if (want ? end.rowShown || !end.rowKept : !end.rowShown) v.push(`${dir}: the row is ${end.rowKept ? (end.rowShown ? "shown" : "hidden") : "gone"} at the end`);
        if (!want && (Math.abs(z.o - 1) > 0.01 || Math.abs(z.top - runs.collapse.f[0].top) > 0.5)) v.push(`expand: it ends at opacity ${z.o}, top ${z.top} px (not where it started the collapse: ${runs.collapse.f[0].top} px)`);
        if (Math.abs(end.barH - end.varH) > 0.5) v.push(`${dir}: --playlist-bar-h is ${end.varH} px, the bar ${end.barH} px`);
        // the grid isn't re-fit by the bar: no column jump, its cards don't move
        if (cols.length > 1) v.push(`${dir}: the grid's columns changed ${cols.join(" → ")}`);
        if (dy > 0.5) v.push(`${dir}: the grid's first card moved ${dy.toFixed(1)} px`);
        const bad = props.filter((p) => !["transform", "opacity", "translate", "rotate", "scale"].includes(p));
        if (bad.length) v.push(`${dir}: the bar animates ${bad.join(", ")} (transform / opacity only)`);
        if (mode === "on") {
          if (moving("chev") < 3) v.push(`${dir}: the chevron jumped (${moving("chev")} frames turning)`);
          if (moving("top") < 3) v.push(`${dir}: the bar's edge jumped (${moving("top")} frames moving)`);
          if (fading < 2) v.push(`${dir}: the row didn't fade (${fading} frames between)`);
          if (!props.length) v.push(`${dir}: nothing in the bar animated`);
        } else {
          // nothing moves (the chevron and the edge change at once, the row stays where it is while shown); the row fades
          const rowMoves = fr.filter((x, i) => i && x.rowY != null && fr[i - 1].rowY != null && x.o > 0.02 && fr[i - 1].o > 0.02 && Math.abs(x.rowY - fr[i - 1].rowY) > 0.75).length;
          const moves = props.filter((p) => ["transform", "translate", "rotate", "scale"].includes(p));
          if (moving("chev") || moving("top") || rowMoves || moves.length) v.push(`${mode}: ${dir} moves (chevron ${moving("chev")}, edge ${moving("top")}, row ${rowMoves} frames; animates [${moves.join(", ")}])`);
          if (!fading) v.push(`${mode}: ${dir}: the row popped ${want ? "out" : "in"} (no in-between opacity frame)`);
        }
      }
      await reducedMotion(false);
      win.webContents.sendInputEvent({ type: "mouseMove", x: 5, y: 5 });
      return v;
    };
    // the playing card's ring and pulse: the card's own ::before / ::after, behind its thumbnail, moving with it (same box, also after the card
    // scrolls in from off screen, where content-visibility skipped it), pulsing by opacity alone (no repaint of the card),
    // gone under no-glow while the card's ring stays. Screenshot look-playingGlow.png.
    await cell("look:playingGlow", async () => {
      const v = [], J = JSON.stringify;
      const lib = (await http("GET", "/library")).json ?? [];
      const vid = lib.filter((i) => !i.isScene).map((i) => i.videoPath).pop();
      if (!vid) return ["no library video to play — proved nothing"];
      await post("/apply", { path: vid });
      for (let i = 0; i < 60 && (await http("GET", "/current")).json?.path !== vid; i++) await sleep(250);
      try {
        await win.loadURL(withToken(U + "/")); await js(PAGE); await tab("Library"); await sleep(600);
        const read = `(() => { const sc = document.querySelector(".lib-scroll"), c = sc?.querySelector(".card.playing"), g = c;
          const R = (e) => { const r = e.getBoundingClientRect(); return [r.left, r.top, r.width, r.height]; };
          const pulse = g ? getComputedStyle(g, "::after") : null;
          return c && g ? { card: R(c), glow: R(g), op: +pulse.opacity, pulseShown: pulse.display !== "none", ring: getComputedStyle(c, "::before").backgroundColor,
            anims: c.getAnimations({ subtree: true }).map((a) => a.animationName).filter((n) => n === "pulse-glow-op") } : { card: !!c, glow: !!g }; })()`;
        // from off screen: scroll away, then bring the card into view (the live app keeps it skipped until then)
        await js(`(() => { const sc = document.querySelector(".lib-scroll"); sc.scrollTo({ top: sc.scrollHeight, behavior: "instant" }); })()`); await sleep(300);
        await js(`document.querySelector(".lib-scroll .card.playing")?.scrollIntoView({ block: "center", behavior: "instant" })`); await sleep(400);
        const a = await js(read);
        if (!a.card || !a.glow || !Array.isArray(a.card)) return [`no playing card or no glow (${J(a)}) — proved nothing`];
        const off = Math.max(...a.card.map((x, i) => Math.abs(x - a.glow[i])));
        if (off > 1.5) v.push(`the glow isn't on the playing card: card ${J(a.card.map(Math.round))}, glow ${J(a.glow.map(Math.round))}`);
        if (!a.anims.includes("pulse-glow-op")) v.push(`the glow doesn't pulse (animations ${J(a.anims)})`);
        if (!/rgb/.test(a.ring)) v.push(`the card lost its ring (${a.ring})`);
        // the halo fits inside the scroll's padding: past it, a card at the grid's edge has its glow cut off in a straight line
        const reach = await js(`(() => { const c = document.querySelector(".lib-scroll .card.playing"), p = getComputedStyle(c, "::after");
          const n = (p.boxShadow.match(/(-?[\\d.]+)px/g) || []).map(parseFloat); const inset = -parseFloat(p.left) || 0;
          return { reach: inset + (n[2] || 0) + (n[3] || 0), pad: parseFloat(getComputedStyle(c.closest(".scroll")).paddingRight) }; })()`);
        if (!(reach.reach <= reach.pad)) v.push(`the glow reaches ${reach.reach} px past the card, past the scroll's ${reach.pad} px padding: clipped at the grid's edge`);
        const ops = [];
        for (let i = 0; i < 12; i++) { ops.push((await js(read)).op); await sleep(150); }
        if (Math.max(...ops) - Math.min(...ops) < 0.3) v.push(`the pulse is too faint to see: opacity ${Math.min(...ops).toFixed(2)}–${Math.max(...ops).toFixed(2)}`);
        // hovered, the card lifts 3 px (its ring and pulse are its own pseudo-elements, so they lift with it)
        const cc = await js(`(() => { const r = document.querySelector(".lib-scroll .card.playing").getBoundingClientRect(); return { x: r.left + r.width / 2, y: r.top + r.height / 2 }; })()`);
        win.webContents.sendInputEvent({ type: "mouseMove", x: Math.round(cc.x), y: Math.round(cc.y) }); await sleep(400);
        const hv = await js(read);
        if (!(a.card[1] - hv.card[1] > 2)) v.push(`hovered, the playing card didn't lift (top ${a.card[1].toFixed(1)} -> ${hv.card[1].toFixed(1)})`);
        win.webContents.sendInputEvent({ type: "mouseMove", x: 2, y: 2 }); await sleep(400);
        await shot("look-playingGlow");
        // the corners at the pulse's brightness levels: the glow held at fixed phases (its own animation paused there), the
        // card's top-left and bottom-right corners captured at 8x: look-playingGlow-corner-<phase>-<tl|br>.png
        const d = dbg();
        for (const [name, frac] of [["dim", 0], ["quarter", 0.15], ["half", 0.25], ["full", 0.5]]) {
          const box = await js(`(() => { const sc = document.querySelector(".lib-scroll"), c = sc.querySelector(".card.playing"), g = c;
            const an = c.getAnimations({ subtree: true }).find((a) => a.animationName === "pulse-glow-op"); an.pause(); an.currentTime = ${frac} * 1800;
            const r = c.getBoundingClientRect(); return { x: r.left, y: r.top, w: r.width, h: r.height, op: +getComputedStyle(g).opacity }; })()`);
          await sleep(250);
          for (const [corner, x, y] of [["tl", box.x - 14, box.y - 14], ["br", box.x + box.w - 26, box.y + box.h - 26]]) {
            const r = await d.sendCommand("Page.captureScreenshot", { format: "png", clip: { x, y, width: 40, height: 40, scale: 8 } });
            fs.writeFileSync(path.join(OUT, `look-playingGlow-corner-${name}-${corner}.png`), Buffer.from(r.data, "base64"));
          }
          console.log(`        corner shots at ${name}: opacity ${box.op.toFixed(2)}`);
        }
        await js(`document.querySelector(".lib-scroll .card.playing").getAnimations({ subtree: true }).find((a) => a.animationName === "pulse-glow-op").play()`);
        // the open page doesn't see a /settings POST: reload, back to the playing card
        await setSettings({ glows: false }); await win.loadURL(withToken(U + "/")); await js(PAGE); await tab("Library"); await sleep(600);
        await js(`document.querySelector(".lib-scroll .card.playing")?.scrollIntoView({ block: "center", behavior: "instant" })`); await sleep(300);
        const ng = await js(read);
        if (ng.pulseShown) v.push("no-glow: the pulse is still shown");
        if (!/rgb/.test(ng.ring ?? "")) v.push(`no-glow: the card lost its ring (${ng.ring})`);
        // motion off: no loop but the spinner, so the glow holds still (shown, no animation)
        await setSettings({ glows: true, morphs: false }); await win.loadURL(withToken(U + "/")); await js(PAGE); await tab("Library"); await sleep(600);
        await js(`document.querySelector(".lib-scroll .card.playing")?.scrollIntoView({ block: "center", behavior: "instant" })`); await sleep(300);
        const nm = await js(read);
        if (!nm.glow || nm.anims?.length || !(nm.op > 0.3) || !nm.pulseShown) v.push(`motion off: the glow should hold still and stay shown (${J({ anims: nm.anims, op: nm.op })})`);
        console.log(`        ${J({ off: +off.toFixed(2), ops: ops.map((x) => +x.toFixed(2)), ring: a.ring.slice(0, 40) })}`);
      } finally { await setSettings({ glows: true, morphs: true }); }
      return v;
    });

    await cell("look:plFold", () => fold("on"));
    await cell("look:plFold:off", () => fold("off"));
    await cell("look:plFold:reduced", () => fold("reduced"));
    await setMotion(true);

    // ---- tab slide ----
    const slide = async (mode) => {
      await setMotion(mode !== "off"); await reducedMotion(mode === "reduced"); await sleep(300);
      await tab("Browse"); await sleep(300);
      const r = await page(`const pill = document.querySelector(".tabs .tab-pill");
        const x0 = pill ? new DOMMatrixReadOnly(getComputedStyle(pill).transform === "none" ? undefined : getComputedStyle(pill).transform).m41 : null;
        const s = ${MO.SAMPLE({ page: ".lib-scroll" }, 500)};
        m.byText(".tab", "Library").click();
        const xs = []; const anims = []; const t0 = performance.now();
        await new Promise((res) => { const f = () => {
          const p = document.querySelector(".tabs .tab-pill");
          xs.push(p ? new DOMMatrixReadOnly(getComputedStyle(p).transform === "none" ? undefined : getComputedStyle(p).transform).m41 : null);
          const sc = document.querySelector(".scroll");
          if (sc) for (const a of sc.getAnimations()) { const k = a.effect?.getKeyframes?.() ?? []; anims.push(...k.flatMap((x) => Object.keys(x).filter((p) => !["offset", "easing", "composite", "computedOffset"].includes(p)))); }
          if (performance.now() - t0 < 500) requestAnimationFrame(f); else res(); }; requestAnimationFrame(f); });
        return { pill: !!pill, x0, xs, props: [...new Set(anims)], fr: await s };`);
      const v = [];
      if (!r.pill) return ["no sliding pill (.tabs .tab-pill)"];
      const x1 = r.xs[r.xs.length - 1];
      const between = r.xs.filter((x) => x != null && Math.abs(x - r.x0) > 1 && Math.abs(x - x1) > 1).length;
      console.log(`        pill ${r.x0?.toFixed(0)} → ${x1?.toFixed(0)}, ${between} frames between, page animates [${r.props.join(", ")}]`);
      if (!(x1 > r.x0 + 10)) v.push(`the pill didn't move to Library (${r.x0} → ${x1})`);
      if (mode === "on") {
        if (between < 3) v.push(`the pill jumped (${between} frames between)`);
        if (!r.props.length) v.push("the page didn't slide/fade in");
        const bad = r.props.filter((p) => !["transform", "opacity", "translate"].includes(p));
        if (bad.length) v.push(`the page animates ${bad.join(", ")} (transform / opacity only)`);
      } else {
        if (between > 0) v.push(`${mode}: the pill still slides (${between} frames between)`);
        const moves = r.props.filter((p) => p !== "opacity");
        if (moves.length) v.push(`${mode}: the page moves (${moves.join(", ")})`);
        console.log(`        ${mode}: page opacity ${MO.brief(r.fr.page)}`);
        // its box isn't judged: the top bar's own height changes between the tabs' controls, which moves the page's top (not
        // an animation — the page animates opacity alone, checked above)
        v.push(...MO.judge(`${mode}: the page`, r.fr.page, { appear: true, still: false }));
      }
      await shot(`tabs-slide-${mode}`);
      return v;
    };
    await cell("tabs:slide", () => slide("on"));
    await cell("tabs:slide:off", () => slide("off"));
    await cell("tabs:slide:reduced", () => slide("reduced"));
    // the switch itself shows nothing: flipping "Smooth window animations" on the Settings page renames the page's and the
    // sections' appear animations, which CSS restarts — App.tsx finishes what the switch started, so nothing fades or moves
    await cell("motion:switch", async () => {
      const v = [];
      await reducedMotion(false); await setMotion(true); await sleep(600);
      for (const to of [false, true]) {
        const r = await page(`const row = [...document.querySelectorAll(".srow")].find((r) => r.querySelector(".slabel")?.textContent.includes("Smooth window animations"));
          const cb = row?.querySelector("input[type=checkbox]"); if (!cb) return null;
          const s = ${MO.SAMPLE({ page: ".scroll.settings", section: ".scroll.settings .ssection" }, 500)};
          await new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r))); cb.click(); return await s;`);
        if (!r) return ["no Smooth window animations row on Settings"];
        for (const k of ["page", "section"]) {
          const dip = r[k].filter((f) => f[1] != null && f[1] < 0.95).length;
          console.log(`        motion ${to ? "on" : "off"}: ${k} opacity ${MO.brief(r[k])}`);
          if (dip) v.push(`turning motion ${to ? "on" : "off"}: the ${k} faded in again (${dip} frames)`);
          v.push(...MO.judge(`turning motion ${to ? "on" : "off"}: the ${k}`, r[k], { size: false }));
        }
        await sleep(400);
      }
      await setMotion(true);
      return v;
    });
    // ---- the segmented control (components/Segmented.tsx), on the Settings level picker in the top bar ----
    // seg:glide: Basic → Expert, the highlight moves on transform through in-between frames (a spring: it passes the end a
    // little and settles), lands centred on Expert at its width; :off / :reduced it jumps. Both window sizes.
    const LV = (l) => `document.querySelector('[data-settings-level] [data-level="${l}"]')`;
    const segGlide = async (mode, W, H) => {
      await resize(W, H);
      await setMotion(mode !== "off"); await reducedMotion(mode === "reduced"); await sleep(300);
      await page(`${LV("basic")}?.click(); await m.sleep(800);`);
      try { return await segGlideAt(mode, W, H); } finally { await page(`${LV("standard")}?.click(); await m.sleep(600);`); await reducedMotion(false); }
    };
    const segGlideAt = async (mode, W, H) => {
      const r = await page(`const g = document.querySelector("[data-settings-level]"), hl = g?.querySelector(".seg-hl"); if (!hl) return null;
        const X = () => new DOMMatrixReadOnly(getComputedStyle(hl).transform === "none" ? undefined : getComputedStyle(hl).transform).m41;
        const x0 = X(); ${LV("expert")}.click(); const xs = [], props = new Set(); const t0 = performance.now();
        await new Promise((res) => { const f = () => { xs.push(X());
          for (const a of hl.getAnimations()) props.add(a.transitionProperty ?? Object.keys(a.effect?.getKeyframes?.()[0] ?? {}).join());
          if (performance.now() - t0 < 800) requestAnimationFrame(f); else res(); }; requestAnimationFrame(f); });
        const on = g.querySelector('[aria-checked="true"]'), h = hl.getBoundingClientRect(), o = on.getBoundingClientRect();
        return { x0, xs, props: [...props], on: on.dataset.level, dc: (h.x + h.width / 2) - (o.x + o.width / 2), dw: h.width - o.width,
          inTopbar: !!g.closest(".topbar") };`);
      const v = [];
      if (!r) return ["no segmented level picker ([data-settings-level] .seg-hl)"];
      const x1 = r.xs[r.xs.length - 1], peak = Math.max(...r.xs);
      const n = r.xs.filter((x) => Math.abs(x - r.x0) > 1 && Math.abs(x - x1) > 1).length;
      console.log(`        ${W}x${H} highlight ${r.x0.toFixed(1)} → ${x1.toFixed(1)} (peak ${peak.toFixed(1)}), ${n} frames between, animates [${r.props}]`);
      if (!r.inTopbar) v.push("the level picker isn't in the top bar");
      if (r.on !== "expert") v.push(`the checked option is ${r.on}, not expert`);
      if (!(x1 > r.x0 + 30)) v.push(`the highlight didn't move to Expert (${r.x0} → ${x1})`);
      if (Math.abs(r.dc) > 1 || Math.abs(r.dw) > 1) v.push(`the highlight landed ${r.dc.toFixed(2)} px off Expert's centre, ${r.dw.toFixed(2)} px off its width`);
      if (mode === "on") {
        if (n < 3) v.push(`the highlight jumped (${n} frames between)`);
        if (!(peak > x1 + 0.5)) v.push(`no spring: the highlight never passes its end (peak ${peak.toFixed(2)}, end ${x1.toFixed(2)})`);
        const bad = r.props.filter((p) => p && p !== "transform");
        if (bad.length) v.push(`it animates ${bad.join(", ")} (transform only)`);
      } else if (n) v.push(`${mode}: the highlight still glides (${n} frames between)`);
      // a picture mid-glide (motion on): back to Basic, captured on the way
      await page(`${LV("basic")}.click();`); await sleep(mode === "on" ? 120 : 30); await shot(`seg-${W}x${H}-${mode}-midglide`);
      await sleep(700);
      return v;
    };
    for (const [W, H] of [[1920, 1080], [1100, 700]]) {
      await cell(`seg:glide:${W}x${H}`, () => segGlide("on", W, H));
      await cell(`seg:jump:${W}x${H}`, () => segGlide("off", W, H));
    }
    await cell("seg:jump:reduced", () => segGlide("reduced", 1400, 900));
    await setMotion(true); await resize(1400, 900);
    // seg:keys: a radiogroup — only the checked option is a Tab stop; → / ← / End / Home move the choice and the focus (and
    // the setting saves); the key never reaches anything else (default prevented)
    await cell("seg:keys", async () => {
      const v = [];
      await tab("Settings"); await page(`${LV("standard")}?.click(); await m.sleep(500);`);
      const step = (k) => page(`const g = document.querySelector("[data-settings-level]"); const f = g.querySelector('[aria-checked="true"]'); f.focus();
        const e = new KeyboardEvent("keydown", { key: ${JSON.stringify(k)}, bubbles: true, cancelable: true }); document.activeElement.dispatchEvent(e); await m.sleep(400);
        const on = g.querySelector('[aria-checked="true"]');
        return { on: on?.dataset.level, focus: document.activeElement?.dataset.level ?? null, prevented: e.defaultPrevented,
          stops: [...g.querySelectorAll("[role=radio]")].filter((b) => b.tabIndex === 0).map((b) => b.dataset.level) };`);
      for (const [k, want] of [["ArrowRight", "advanced"], ["ArrowLeft", "standard"], ["End", "expert"], ["Home", "basic"], ["ArrowLeft", "expert"]]) {
        const r = await step(k);
        if (r.on !== want || r.focus !== want) v.push(`${k}: checked ${r.on}, focused ${r.focus} (want ${want})`);
        if (!r.prevented) v.push(`${k}: the key wasn't taken (default not prevented)`);
        if (r.stops.join() !== want) v.push(`${k}: Tab stops ${JSON.stringify(r.stops)} (only the checked option)`);
      }
      const saved = (await http("GET", "/settings")).json?.settingsLevel;
      if (saved !== "expert") v.push(`the keyboard choice didn't save (settingsLevel ${saved})`);
      await page(`${LV("standard")}?.click(); await m.sleep(500);`);
      return v;
    });
    // seg:glow: the highlight glows (brighter while its option is hovered), none under no-glow; under bg-live the track goes
    // translucent like the other chrome
    await cell("seg:glow", async () => {
      const v = [];
      await tab("Settings");
      const r = await page(`const root = document.documentElement, g = document.querySelector("[data-settings-level]"), hl = g?.querySelector(".seg-hl");
        if (!hl) return null; const out = { on: getComputedStyle(hl).boxShadow };
        root.classList.add("no-glow"); await m.sleep(50); out.off = getComputedStyle(hl).boxShadow; root.classList.remove("no-glow");
        const had = root.classList.contains("bg-live"); out.solid = getComputedStyle(g).backgroundColor;
        root.classList.add("bg-live"); await m.sleep(50); out.live = getComputedStyle(g).backgroundColor; if (!had) root.classList.remove("bg-live");
        return out;`);
      if (!r) return ["no segmented level picker"];
      if (!r.on || r.on === "none") v.push(`glows on: the highlight has no glow (${r.on})`);
      if (r.off !== "none") v.push(`no-glow: the highlight still glows (${r.off})`);
      if (r.solid === r.live) v.push(`bg-live: the track's fill doesn't go translucent (${r.live})`);
      return v;
    });
    // look:textShadow — Settings → "Text shadow" (:root.text-shadow, index.css): Netflix's subtitle shadow on all text. Clicked
    // on, it applies at once (no reload) and saves; body text, a Settings label and a tab button carry the drop shadow (`2px 1.9px 2px`, black); text on
    // an accent fill (its colour is --accent-fg) and text in the accent or a state colour carry none; no-glow keeps it. Under bg-live (a static backdrop, bright on the
    // right, dark on the left, stands in for the wallpaper: LIASCAPE_TS_BACKDROP=<image> puts a real one on the bright side)
    // no text inside an element that already draws bg-live's black drop-shadow filter carries a text-shadow too, and the
    // sidebar title's pixels are the same with the option on or off (no doubled shadow). With bg-live off, on a white panel,
    // the sidebar title draws it through its clamp (a filter on the unclipped wrapper). Clicked
    // off, it's gone. Screenshots look-textShadow-*.png
    await cell("look:textShadow", async () => {
      const v = [], J = JSON.stringify, SHADOW = /^(rgb\(0, 0, 0\)|oklch\(0 0 0\)) 2px 1\.9px 2px$/; // black: the theme's crust rounded (index.css --ts-c)
      // the row's name is the label's first text node: an Advanced row's label also holds its "Advanced" tag (Settings.tsx Row)
      const ROW = `[...document.querySelectorAll(".srow")].find((r) => r.querySelector(".slabel-row")?.firstChild?.textContent?.trim() === "Text shadow")`;
      // the computed text-shadow of: body, a Settings label, a top-bar tab (a button: Chromium resets its text-shadow), every
      // element showing its own text in --accent-fg (on an accent fill), the root class
      const READ = `const root = document.documentElement, ts = (e) => e ? getComputedStyle(e).textShadow : null;
        const probe = document.createElement("span"); probe.style.color = "var(--accent-fg)"; document.body.append(probe);
        const fg = getComputedStyle(probe).color; probe.remove();
        const own = (e) => [...e.childNodes].some((n) => n.nodeType === 3 && n.textContent.trim());
        const filled = [...document.querySelectorAll("body *")].filter((e) => own(e) && e.getClientRects().length && getComputedStyle(e).color === fg);
        return { cls: root.classList.contains("text-shadow"), body: ts(document.body), label: ts(document.querySelector(".srow .slabel")),
          tab: ts(document.querySelector(".tab:not(.active)")), nFilled: filled.length,
          filledShadowed: filled.filter((e) => ts(e) !== "none").map((e) => e.className + ":" + e.textContent.trim().slice(0, 16)),
          ...(() => { // text in the accent or a state colour never takes the plain offset copy (on it, or from a shadowing filter
            // above it): a grey copy under a coloured letter reads as dirt; it takes the tinted halo or none (look:textShadowTint)
            const col = (v) => { const s = document.createElement("span"); s.style.color = v; document.body.append(s); const c = getComputedStyle(s).color; s.remove(); return c; };
            const lit = new Set(["var(--accent)", "var(--accent-hover)", "var(--danger)", "var(--success)", "var(--warn)"].map(col));
            const filtered = (e) => { for (let a = e; a; a = a.parentElement) if (/2px 1\.9px/.test(getComputedStyle(a).filter)) return true; return false; };
            const els = [...document.querySelectorAll("body *")].filter((e) => own(e) && e.getClientRects().length && lit.has(getComputedStyle(e).color));
            return { nLit: els.length, litShadowed: els.filter((e) => /2px 1\.9px/.test(ts(e)) || filtered(e)).map((e) => e.className + ":" + e.textContent.trim().slice(0, 16)) }; })() };`;
      // (Settings is a lazy chunk: a first visit can take seconds to mount)
      // text whose own overflow clip cuts its text-shadow off (a hard-edged dark box on a bright backdrop): an element showing its
      // own text with a shadow, overflow not visible, no fill of its own (a fill's edge shows anyway: the clip adds none) and
      // less padding than the shadow's reach on some side
      const CLIPS = `const own = (e) => [...e.childNodes].some((n) => n.nodeType === 3 && n.textContent.trim());
        return [...document.querySelectorAll("body *")].filter((e) => { if (!own(e) || !e.getClientRects().length) return false; const cs = getComputedStyle(e);
          if (cs.textShadow === "none" || (cs.overflowX === "visible" && cs.overflowY === "visible") || cs.backgroundColor !== "rgba(0, 0, 0, 0)") return false;
          return Math.min(...["Top", "Right", "Bottom", "Left"].map((k) => parseFloat(cs["padding" + k]))) < 7; })
          .map((e) => e.className + ":" + e.textContent.trim().slice(0, 16));`;
      // text a black drop-shadow filter covers that carries a text-shadow as well (`twice`), or a filter inside another (`nested`)
      const DBL = `const own = (e) => [...e.childNodes].some((n) => n.nodeType === 3 && n.textContent.trim());
          const f = [...document.querySelectorAll("body *")].filter((e) => /drop-shadow\\((rgba?\\(0, 0, 0|oklch\\(0 0 0)/.test(getComputedStyle(e).filter) && e.getClientRects().length);
          const withText = f.filter((e) => [e, ...e.querySelectorAll("*")].some(own));
          const name = (x) => x.className + ":" + x.textContent.trim().slice(0, 16);
          return { n: withText.length, twice: withText.flatMap((e) => [e, ...e.querySelectorAll("*")].filter((x) => own(x) && getComputedStyle(x).textShadow !== "none").map(name)),
            nested: withText.filter((e) => f.some((o) => o !== e && o.contains(e))).map(name) };`;
      // the messages no wait brings up here, by the app's own classes: a notice beside a Settings row and an error's, both under
      // the top bar, Browse's failed read, a failure on a card. Judged with the page's own text by READ, CLIPS and DBL
      const SAY = `document.querySelectorAll(".ts-say").forEach((e) => e.remove());
        const row = document.querySelector(".srow .slabel-row"), bar = document.querySelector(".topbar"), pg = document.querySelector(".settings");
        const put = (at, html) => { const d = document.createElement("div"); d.innerHTML = html; const e = d.firstElementChild; e.classList.add("ts-say"); if (at === pg) at.prepend(e); else at.append(e); }; // the page's own at its top, on the picture
        put(row, '<span class="notice">Saying row</span>'); put(row, '<span class="notice err">Saying rowerr</span>');
        put(bar, '<span class="notice" data-notice="screens">Saying bar</span>'); put(bar, '<span class="notice err" data-notice="undo">Saying barerr</span>');
        put(pg, '<div class="grid-msg alone"><span>Saying grid</span></div>');
        put(pg, '<div style="position:relative;height:160px"><div class="dl-failed"><div class="dl-failed-in"><span class="dl-failed-text">Saying card</span><button class="dl-retry">Saying retry</button></div></div></div>');
        await m.sleep(350);
        // a drop-shadow in a colour that shows: another filter, or a transparent one, shadows nothing
        const drop = (f) => [...f.matchAll(/drop-shadow\\(((?:[^()]|\\([^()]*\\))*)\\)/g)].some((s) => !/transparent|rgba\\([^)]*,\\s*0\\)|\\/\\s*0%?\\)/.test(s[1]));
        return [...document.querySelectorAll(".ts-say, .ts-say *")].filter((e) => /^Saying \\w+$/.test(e.textContent) && !e.children.length).map((e) => { const c = getComputedStyle(e);
          return { what: e.textContent.slice(7), shadow: c.textShadow !== "none" || drop(c.filter), cls: e.className }; });`;
      const says = async (when, want) => { // `want`: whose words carry a shadow
        const got = await page(SAY); if (got.length !== 7) v.push(`${when}: ${got.length} of 7 messages up — proved nothing`);
        for (const g of got) if (g.shadow !== want.includes(g.what)) v.push(`${when}: the message "${g.what}" ${g.shadow ? "is shadowed" : "has no shadow"}`);
        const d = await page(DBL), r = await page(READ), c = await page(CLIPS);
        if (d.twice.length || d.nested.length) v.push(`${when}, messages up: doubled shadow: ${[...d.twice, ...d.nested].join(", ")}`);
        if (c.length) v.push(`${when}, messages up: a shadow cut off at its text's box: ${c.join(", ")}`);
        if (r.litShadowed.length || r.filledShadowed.length) v.push(`${when}, messages up: coloured or filled text carries the plain copy: ${[...r.litShadowed, ...r.filledShadowed].join(", ")}`);
        await shot(`look-textShadow-says-${when.replace(/\W+/g, "")}`);
        await page(`document.querySelectorAll(".ts-say").forEach((e) => e.remove());`);
      };
      const click = (on) => page(`for (let w = 0; w < 8000 && !(${ROW}); w += 100) await m.sleep(100);
        const r = ${ROW}; const cb = r?.querySelector("input[type=checkbox]"); if (!cb) return false;
        if (cb.checked !== ${on}) cb.click(); return true;`);
      const saved = async (want) => { for (let i = 0; i < 40; i++) { if ((await http("GET", "/settings")).json?.textShadow === want) return true; await sleep(100); } return false; };
      // a static backdrop over the wallpaper's video (a moving picture would make the pixel comparisons meaningless)
      const img = E.LIASCAPE_TS_BACKDROP ? `url(data:image/jpeg;base64,${fs.readFileSync(E.LIASCAPE_TS_BACKDROP).toString("base64")}) center / cover` : "none";
      const BACKDROP = `(() => { document.querySelector(".ts-probe-bg")?.remove(); document.querySelectorAll(".settings-bg").forEach((e) => e.style.visibility = "hidden");
        const d = document.createElement("div"); d.className = "ts-probe-bg";
        d.style.cssText = "position:fixed;inset:0;z-index:0;pointer-events:none;background:linear-gradient(90deg,#15151f 0 40%,transparent 40%)," + ${J(img)} + ",#fff";
        document.querySelector(".app").prepend(d); return true; })()`;
      const openSide = async () => {
        await tab("Library");
        await page(`const c = document.querySelector(".card.lib .thumb-wrap"); const r = c.getBoundingClientRect();
          c.dispatchEvent(new MouseEvent("contextmenu", { bubbles: true, cancelable: true, clientX: r.x + 10, clientY: r.y + 10 }));`);
        await sleep(900);
        return page(`const h = document.querySelector(".side-panel:not(.closing) .side-head h2"); if (!h) return null; const b = h.getBoundingClientRect();
          const w = h.closest(".side-head-text"), cs = getComputedStyle(w);
          return { x: b.x, y: b.y, w: b.width, h: b.height, title: getComputedStyle(h).textShadow, filter: cs.filter, wrapClips: cs.overflow !== "visible" };`);
      };
      // mean brightness (0–255) of a window rect
      const lum = async (x, y, w, h) => { const bm = (await win.webContents.capturePage({ x: Math.round(x), y: Math.round(y), width: Math.round(w), height: Math.round(h) })).toBitmap();
        let s = 0; for (let i = 0; i < bm.length; i += 4) s += (bm[i] + bm[i + 1] + bm[i + 2]) / 3; return s / (bm.length / 4); };
      const pixels = async (r) => (await win.webContents.capturePage({ x: Math.round(r.x - 10), y: Math.round(r.y - 6), width: Math.round(r.w + 20), height: Math.round(r.h + 12) })).toBitmap();
      // "Text shadow" is an Advanced row (src/settingsLevel.ts): below that level Settings doesn't show it. Raised to Advanced
      // (Expert shows it too) and put back after
      const level0 = (await http("GET", "/settings")).json?.settingsLevel;
      const level = level0 === "expert" ? "expert" : "advanced";
      try {
        await setSettings({ textShadow: false, liveWallpaperBehindAllTabs: false, glows: true, settingsLevel: level });
        await win.loadURL(withToken(U + "/")); await js(PAGE); await tab("Settings"); await sleep(600);
        // off (the default)
        const off = await page(READ);
        if (off.cls || off.body !== "none" || off.label !== "none") v.push(`off: text still shadowed (${J({ cls: off.cls, body: off.body, label: off.label })})`);
        await says("off", []);
        // on: live, through the row's checkbox
        if (!(await click(true))) return ["no Text shadow row on Settings — proved nothing"];
        await sleep(300);
        const on = await page(READ);
        if (!on.cls) v.push("on: <html> lacks text-shadow (not applied live)");
        for (const k of ["body", "label", "tab"]) if (!SHADOW.test(on[k] ?? "")) v.push(`on: the ${k} text has no subtitle shadow (${on[k]})`);
        if (!on.nFilled) v.push("on: no text on an accent fill on Settings to check — proved nothing");
        if (on.filledShadowed.length) v.push(`on: text on an accent fill is shadowed: ${on.filledShadowed.join(", ")}`);
        if (!on.nLit) v.push("on: no accent / state-coloured text on Settings to check — proved nothing");
        if (on.litShadowed.length) v.push(`on: coloured text (accent / state colour) carries the plain offset copy: ${on.litShadowed.join(", ")}`);
        if (!(await saved(true))) v.push("turning Text shadow on wasn't saved (textShadow !== true)");
        // a light theme (its crust light, its letters dark) turns the shadow white; the theme's own crust comes back after
        const lt = await page(`const r = document.documentElement, was = r.style.getPropertyValue("--bg-crust");
          r.style.setProperty("--bg-crust", "#dce0e8"); const light = getComputedStyle(document.body).textShadow;
          r.style.setProperty("--bg-crust", "#11111b"); const dark = getComputedStyle(document.body).textShadow;
          if (was) r.style.setProperty("--bg-crust", was); else r.style.removeProperty("--bg-crust"); return { light, dark };`);
        if (!/^(rgb\(255, 255, 255\)|oklch\(1 0 0\)) 2px 1\.9px 2px$/.test(lt.light ?? "")) v.push(`light theme: the shadow isn't white (${lt.light})`);
        if (!SHADOW.test(lt.dark ?? "")) v.push(`dark crust: the shadow isn't black (${lt.dark})`);
        const cut = new Set(await page(CLIPS));
        const ALL = ["row", "rowerr", "bar", "barerr", "grid", "card"]; // (Retry sits on an accent fill)
        await says("on", ALL);
        // no-glow: not a glow, so it stays
        const ng = await page(`document.documentElement.classList.add("no-glow"); await m.sleep(50); const r = (() => { ${READ} })();
          document.documentElement.classList.remove("no-glow"); return r;`);
        if (!SHADOW.test(ng.label ?? "")) v.push(`no-glow: the subtitle shadow went with the glows (${ng.label})`);
        console.log(`        on: body ${on.body}, ${on.nFilled} accent-fill texts unshadowed`);

        // bg-live, set through the saved settings (a reload: the class comes back from them)
        await setSettings({ liveWallpaperBehindAllTabs: true });
        await win.loadURL(withToken(U + "/")); await js(PAGE); await tab("Settings"); await sleep(800); await js(BACKDROP); await sleep(300);
        const live = await page(READ);
        if (!live.cls) v.push("bg-live, reloaded: <html> lacks text-shadow (not restored from the saved setting)");
        if (!SHADOW.test(live.label ?? "")) v.push(`bg-live: the Settings label lost its shadow (${live.label})`);
        await says("bg-live", ALL);
        await shot("look-textShadow-settings-bglive");
        await page(`document.documentElement.classList.remove("text-shadow");`); await sleep(150);
        await shot("look-textShadow-settings-bglive-off");
        await says("bg-live, the setting off", ["row", "rowerr", "grid"]); // over the wallpaper itself; the others have a fill
        await page(`document.documentElement.classList.add("text-shadow");`);
        const sl = await openSide();
        if (!sl) return [...v, "bg-live: the item sidebar didn't open — proved nothing"];
        await js(BACKDROP); await sleep(300);
        // inside every element drawing a black drop-shadow filter, no text carries a text-shadow as well
        const dbl = await page(DBL);
        if (!dbl.n) v.push("bg-live: no text under a black drop-shadow filter on screen — proved nothing");
        if (dbl.twice.length) v.push(`bg-live: doubled shadow (text-shadow inside a drop-shadow filter): ${dbl.twice.join(", ")}`);
        if (dbl.nested.length) v.push(`bg-live: doubled shadow (a drop-shadow filter inside another): ${dbl.nested.join(", ")}`);
        for (const x of await page(CLIPS)) cut.add(x);
        const a = await pixels(sl);
        await page(`document.documentElement.classList.remove("text-shadow");`); await sleep(150);
        const b = await pixels(sl);
        await page(`document.documentElement.classList.add("text-shadow");`); await sleep(150);
        let diff = 0; for (let i = 0; i < Math.min(a.length, b.length); i++) diff = Math.max(diff, Math.abs(a[i] - b[i]));
        if (a.length !== b.length || diff > 6) v.push(`bg-live: the sidebar title looks different with the option on (max channel diff ${diff}): its shadow is doubled`);
        await shot("look-textShadow-side-bglive");
        console.log(`        bg-live: ${dbl.n} filtered text blocks, title on vs off max diff ${diff}`);

        // bg-live off: the sidebar title (a two-line clamp, overflow: hidden) on a white panel — its shadow reaches out of its box
        await setSettings({ liveWallpaperBehindAllTabs: false });
        await win.loadURL(withToken(U + "/")); await js(PAGE);
        const so = await openSide();
        if (!so) return [...v, "the item sidebar didn't open — proved nothing"];
        await shot("look-textShadow-side-solid");
        for (const x of await page(CLIPS)) cut.add(x);
        if (cut.size) v.push(`the shadow is cut off at the box of text that clips itself: ${[...cut].join(", ")}`);
        if (so.title !== "none" && !/drop-shadow/.test(so.filter)) v.push(`the sidebar title's shadow is a text-shadow inside its clamp (${so.title}): clipped`);
        if (so.wrapClips) v.push("the sidebar title's wrapper clips its overflow: the filter's shadow is cut off");
        await page(`const s = document.createElement("style"); s.id = "ts-white"; s.textContent = ".side-panel::before { background: #fff !important; }"; document.head.append(s);`); // the panel's fill is its ::before (index.css)
        await sleep(200);
        // the title's own area on the white panel (its letters are light): the shadow darkens it. Whether the clamp cuts it is
        // the structure above (the filter on an unclipped wrapper) and CLIPS: an offset shadow off a one-line title stays inside
        const edge = () => lum(so.x, so.y, Math.min(60, so.w), so.h);
        const lOn = await edge();
        await page(`document.documentElement.classList.remove("text-shadow");`); await sleep(150);
        const lOff = await edge();
        await page(`document.documentElement.classList.add("text-shadow"); document.getElementById("ts-white")?.remove();`);
        console.log(`        solid: brightness of the title's area: on ${lOn.toFixed(1)}, off ${lOff.toFixed(1)}`);
        if (lOff < 225) v.push(`the sidebar title's area isn't the white test panel with light letters (brightness ${lOff.toFixed(0)}) — proved nothing`);
        else if (!(lOff - lOn > 6)) v.push(`the sidebar title draws no shadow (brightness of its area: on ${lOn.toFixed(0)}, off ${lOff.toFixed(0)})`);

        // off again, through the row
        await tab("Settings"); await sleep(400);
        await click(false); await sleep(300);
        const back = await page(READ);
        if (back.cls || back.body !== "none" || back.label !== "none") v.push(`turned off: text still shadowed (${J({ cls: back.cls, body: back.body, label: back.label })})`);
        if (!(await saved(false))) v.push("turning Text shadow off wasn't saved");
      } finally {
        await setSettings({ textShadow: false, liveWallpaperBehindAllTabs: false, glows: true, ...(level0 ? { settingsLevel: level0 } : {}) });
        await win.loadURL(withToken(U + "/")); await js(PAGE); await sleep(400);
      }
      return v;
    });
    // look:textShadowTint — "Text shadow" on coloured text (index.css --ts-tint): the playlist bar's PLAYLIST label (--muted),
    // the accent headings (a Settings section's, the sidebar's) and the sidebar's outlined Delete (--danger) take a halo in their
    // own colour mixed toward the shadow's black (white under a light theme), never the grey offset copy. Measured per element
    // as the eye compares it: the letter's colour against its halo's, and against the bare backdrop with the setting off,
    // over a white and a dark live backdrop (bg-live). Where the backdrop of the halo's other lightness (white under a dark
    // theme's black halo, dark under a light theme's white one) washes the letters out (off: contrast < 3) the halo lifts
    // them to ≥ 3, and it is always within 80 % of the plain black / white halo's contrast. Rendered: over that backdrop
    // the pixels round the letters darken (lighten) with the setting on, under no-glow and motion off too. A coloured letter's
    // halo carries its hue (within 20°). A light theme (its crust,
    // accent and muted from Latte) too; no-glow and motion off keep it; off: none. LIASCAPE_TS_SHOTS=<dir> copies the
    // screenshots there too. Screenshots look-textShadowTint-*.png
    await cell("look:textShadowTint", async () => {
      const v = [], J = JSON.stringify, OUT_DIR = E.LIASCAPE_TS_SHOTS || "";
      const LIGHT = [255, 255, 255], DARK = [0x15, 0x15, 0x1f], HALO_SHARE = 0.24;
      const BACK = (c) => `(() => { document.querySelector(".ts-probe-bg")?.remove(); document.querySelectorAll(".settings-bg").forEach((e) => e.style.visibility = "hidden");
        const d = document.createElement("div"); d.className = "ts-probe-bg"; d.style.cssText = "position:fixed;inset:0;z-index:0;pointer-events:none;background:rgb(${c.join(",")})";
        document.querySelector(".app").prepend(d); return true; })()`;
      // per selector: the letter colour, the first shadow layer's colour, both as sRGB through a canvas (any CSS colour form)
      const READ = (sels) => `const cv = document.createElement("canvas"); cv.width = cv.height = 1; const cx = cv.getContext("2d", { willReadFrequently: true });
        const rgba = (c) => { cx.clearRect(0, 0, 1, 1); cx.fillStyle = "rgb(1, 2, 3)"; cx.fillStyle = c; if (cx.fillStyle === "#010203") return null;
          cx.fillRect(0, 0, 1, 1); const d = cx.getImageData(0, 0, 1, 1).data; return [d[0], d[1], d[2], d[3] / 255]; };
        const first = (s) => s === "none" ? null : (s.match(/^([a-z-]+\\((?:[^()]|\\([^()]*\\))*\\)|#[0-9a-f]+|[a-z]+)/i) || [])[1] || null;
        const probe = document.createElement("span"); probe.style.color = "var(--ts-c, transparent)"; document.body.append(probe); const plain = rgba(getComputedStyle(probe).color); probe.remove();
        const out = {}; for (const sel of ${J(sels)}) { const e = [...document.querySelectorAll(sel)].find((x) => x.getClientRects().length && x.textContent.trim());
          if (!e) { out[sel] = null; continue; } const cs = getComputedStyle(e);
          const lch = (c) => { if (!c) return null; const s = document.createElement("span"); s.style.color = "oklch(from " + c + " l c h)"; document.body.append(s);
            const m = getComputedStyle(s).color.match(/oklch\\(([\\d.]+) ([\\d.]+) ([\\d.]+|none)/); s.remove(); return m ? [+m[1], +m[2], m[3] === "none" ? 0 : +m[3]] : null; };
          out[sel] = { text: rgba(cs.color), shadow: cs.textShadow, halo: first(cs.textShadow) && rgba(first(cs.textShadow)), plain, words: e.textContent.trim().slice(0, 16),
            textLch: lch(cs.color), haloLch: lch(first(cs.textShadow)) }; }
        return out;`;
      const lin = (x) => { x /= 255; return x <= 0.04045 ? x / 12.92 : ((x + 0.055) / 1.055) ** 2.4; };
      const lum = (c) => 0.2126 * lin(c[0]) + 0.7152 * lin(c[1]) + 0.0722 * lin(c[2]);
      const cr = (a, b) => { const x = lum(a), y = lum(b); return (Math.max(x, y) + .05) / (Math.min(x, y) + .05); };
      const over = (c, b) => [0, 1, 2].map((i) => c[3] * c[i] + (1 - c[3]) * b[i]); // a colour with alpha over the backdrop
      const rows = [];
      // judge one sample read with the setting on against the same read with it off
      const judge = (where, sel, on, off) => {
        if (!on || !off) { v.push(`${where}: no ${sel} on screen — proved nothing`); return; }
        if (!on.halo || !on.text) { v.push(`${where}: ${sel} "${on.words}" has no shadow with Text shadow on (${on.shadow})`); return; }
        if (/2px 1\.9px/.test(on.shadow)) v.push(`${where}: ${sel} carries the grey offset copy, not a halo (${on.shadow})`);
        if (on.plain && on.halo.slice(0, 3).every((x, i) => Math.abs(x - on.plain[i]) <= 1)) v.push(`${where}: ${sel}'s halo is the plain shadow colour, not its own (${on.shadow})`);
        if (off.shadow !== "none") v.push(`${where}: ${sel} keeps a shadow with Text shadow off (${off.shadow})`);
        // a coloured letter's halo carries its hue (a neutral near-black would differ from the plain shadow and still be grey);
        // a near-grey letter (--muted) has no hue to carry
        if (!on.textLch || !on.haloLch) v.push(`${where}: ${sel}: couldn't read the hues (${on.shadow}) — proved nothing`);
        else if (on.textLch[1] >= 0.05) {
          const dh = Math.abs(((on.haloLch[2] - on.textLch[2]) % 360 + 540) % 360 - 180);
          rows.push(`${where} ${sel} hue: letter ${on.textLch[2].toFixed(0)}° (chroma ${on.textLch[1].toFixed(3)}), halo ${on.haloLch[2].toFixed(0)}° (chroma ${on.haloLch[1].toFixed(3)})`);
          if (!(on.haloLch[1] > 0.005 && dh < 20)) v.push(`${where}: ${sel}'s halo doesn't carry its colour: letter ${on.textLch[2].toFixed(0)}°, halo ${on.haloLch[2].toFixed(0)}° chroma ${on.haloLch[1].toFixed(3)}`);
        }
        const plainCr = cr(on.text, on.plain);
        for (const [bn, b] of [["light", LIGHT], ["dark", DARK]]) {
          const cOff = cr(on.text, b), cOn = cr(on.text, over(on.halo, b));
          rows.push(`${where} ${sel} over ${bn}: off ${cOff.toFixed(2)}, on ${cOn.toFixed(2)} (plain halo ${plainCr.toFixed(2)})`);
          // the halo parts letters from a backdrop of the other lightness (a black halo from a light picture, a white one from a dark)
          const judged = (lum(on.plain) < 0.5) === (b === LIGHT);
          if (judged && cOff < 3 && !(cOn >= 3 && cOn > cOff)) v.push(`${where}: ${sel} over the ${bn} backdrop stays washed out: contrast off ${cOff.toFixed(2)}, on ${cOn.toFixed(2)}`);
          if (cOn < 0.8 * plainCr) v.push(`${where}: ${sel}'s halo over the ${bn} backdrop is weaker than the plain one: ${cOn.toFixed(2)} vs ${plainCr.toFixed(2)}`);
        }
      };
      const both = async (sels) => {
        const on = await page(READ(sels));
        await page(`document.documentElement.classList.remove("text-shadow");`); await sleep(120);
        const off = await page(READ(sels));
        await page(`document.documentElement.classList.add("text-shadow");`); await sleep(120);
        return { on, off };
      };
      // what the eye sees: round the letters (their text's box, 3 px out) over the backdrop the halo parts them from, setting
      // on vs off, the share of pixels the halo darkens (lightens under a light theme) by more than 10 levels: a halo rings
      // every letter, whatever its declared colour; a zero-blur copy hidden under the letters changes only their antialiased
      // edges, a transparent one nothing (measured: a halo 28–35 %, the zero-blur copy 14–19 %)
      const grab = async (r) => (await win.webContents.capturePage({ x: Math.round(r.x), y: Math.round(r.y), width: Math.round(r.w), height: Math.round(r.h) })).toBitmap();
      const ringed = (a, b, sign) => { let n = 0; const k = Math.min(a.length, b.length);
        for (let i = 0; i < k; i += 4) if (sign * ((b[i] + b[i + 1] + b[i + 2]) - (a[i] + a[i + 1] + a[i + 2])) / 3 > 10) n++; return n / (k / 4); };
      const rendered = async (where, sels, b) => {
        await js(BACK(b)); await sleep(250);
        const rects = await page(`return ${J(sels)}.map((sel) => { const e = [...document.querySelectorAll(sel)].find((x) => x.getClientRects().length && x.textContent.trim()); if (!e) return null;
          const w = document.createTreeWalker(e, NodeFilter.SHOW_TEXT, { acceptNode: (n) => n.textContent.trim() ? 1 : 3 }), ts = []; for (let n; (n = w.nextNode());) ts.push(n);
          const rg = document.createRange(); rg.setStart(ts[0], 0); rg.setEnd(ts[ts.length - 1], ts[ts.length - 1].length); const r = rg.getBoundingClientRect();
          return { x: r.x - 3, y: r.y - 3, w: r.width + 6, h: r.height + 6 }; });`);
        const on = [];
        for (const r of rects) on.push(r && await grab(r));
        await page(`document.documentElement.classList.remove("text-shadow");`); await sleep(150);
        for (let i = 0; i < sels.length; i++) {
          if (!rects[i]) { v.push(`${where}: no ${sels[i]} to measure — proved nothing`); continue; }
          const share = ringed(on[i], await grab(rects[i]), b === LIGHT ? 1 : -1);
          rows.push(`${where} ${sels[i]} rendered over ${b === LIGHT ? "light" : "dark"}: ${(100 * share).toFixed(1)} % of the pixels round the letters changed by the halo`);
          if (!(share > HALO_SHARE)) v.push(`${where}: ${sels[i]}'s halo doesn't show over the ${b === LIGHT ? "light" : "dark"} backdrop (${(100 * share).toFixed(1)} % of the pixels round the letters changed)`);
        }
        await page(`document.documentElement.classList.add("text-shadow");`); await sleep(150);
      };
      const shots = async (name) => {
        for (const [bn, b] of [["light", LIGHT], ["dark", DARK]]) {
          await js(BACK(b)); await sleep(200);
          const f1 = await shot(`look-textShadowTint-${name}-${bn}-on`);
          await page(`document.documentElement.classList.remove("text-shadow");`); await sleep(150);
          const f2 = await shot(`look-textShadowTint-${name}-${bn}-off`);
          await page(`document.documentElement.classList.add("text-shadow");`); await sleep(150);
          if (OUT_DIR) for (const f of [f1, f2]) { fs.mkdirSync(OUT_DIR, { recursive: true }); fs.copyFileSync(f, path.join(OUT_DIR, path.basename(f))); }
        }
      };
      try {
        await setSettings({ textShadow: true, liveWallpaperBehindAllTabs: true, glows: true });
        await win.loadURL(withToken(U + "/")); await js(PAGE); await tab("Library"); await sleep(600);
        // Library: the playlist bar's label
        const LIB = [".playlist-bar-label"];
        let r = await both(LIB); for (const s of LIB) judge("Library", s, r.on[s], r.off[s]);
        await rendered("Library", LIB, LIGHT);
        await shots("library");
        // the item sidebar: its section titles (accent) and the outlined Delete (danger)
        await page(`const c = document.querySelector(".card.lib .thumb-wrap"); const b = c.getBoundingClientRect();
          c.dispatchEvent(new MouseEvent("contextmenu", { bubbles: true, cancelable: true, clientX: b.x + 10, clientY: b.y + 10 }));`);
        await sleep(900);
        const SIDE = [".side-panel:not(.closing) .side-sec-title", ".side-panel:not(.closing) .btn.danger[data-delete]"];
        r = await both(SIDE); for (const s of SIDE) judge("sidebar", s, r.on[s], r.off[s]);
        await rendered("sidebar", SIDE, LIGHT);
        await shots("side");
        // Settings: a section heading (accent); no-glow and motion off keep the halo
        await page(`document.querySelector(".side-panel:not(.closing) .side-close")?.click();`); await sleep(400);
        await tab("Settings"); await sleep(800);
        const SET = [".ssection h3"];
        r = await both(SET); for (const s of SET) judge("Settings", s, r.on[s], r.off[s]);
        await rendered("Settings", SET, LIGHT);
        const base = r.on[SET[0]]?.shadow;
        for (const cls of ["no-glow", "no-motion"]) {
          const x = await page(`document.documentElement.classList.add(${J(cls)}); await m.sleep(80); const r = (() => { ${READ(SET)} })();
            document.documentElement.classList.remove(${J(cls)}); return r;`);
          if (x[SET[0]]?.shadow !== base) v.push(`${cls}: the Settings heading's halo changed (${x[SET[0]]?.shadow} vs ${base})`);
          // and still drawn while the class is on (an ancestor's filter or opacity would hide it with the value unchanged)
          await page(`document.documentElement.classList.add(${J(cls)});`); await sleep(120);
          await rendered(`Settings, ${cls}`, SET, LIGHT);
          await page(`document.documentElement.classList.remove(${J(cls)});`); await sleep(120);
        }
        await shots("settings");
        // a light theme: Latte's crust (the shadow turns white), accent and muted; over a dark backdrop its dark letters wash out
        await tab("Library"); await sleep(500);
        await page(`const r = document.documentElement.style; window.__tsWas = Object.fromEntries(["--bg-crust", "--accent", "--muted"].map((k) => [k, r.getPropertyValue(k)]));
          r.setProperty("--bg-crust", "#dce0e8"); r.setProperty("--accent", "#8839ef"); r.setProperty("--muted", "#9ca0b0");`);
        await sleep(150);
        r = await both(LIB); for (const s of LIB) judge("Library, light theme", s, r.on[s], r.off[s]);
        await rendered("Library, light theme", LIB, DARK);
        await tab("Settings"); await sleep(500);
        r = await both(SET); for (const s of SET) judge("Settings, light theme", s, r.on[s], r.off[s]);
        await rendered("Settings, light theme", SET, DARK);
        await shots("settings-latte");
        await page(`const r = document.documentElement.style; for (const [k, was] of Object.entries(window.__tsWas || {})) if (was) r.setProperty(k, was); else r.removeProperty(k);`);
        for (const x of rows) console.log(`        ${x}`);
      } finally {
        await setSettings({ textShadow: false, liveWallpaperBehindAllTabs: false, glows: true });
        await win.loadURL(withToken(U + "/")); await js(PAGE); await sleep(400);
      }
      return v;
    });
    // look:vramHold — the low-VRAM hold's notice (BarStatus.tsx HoldNotice), set as the backend's vram-hold event sets it
    // (the debug bridge's liascapeDbg.vramHold: a real hold needs a scene and a faked GPU, matrix vram:held). It leads the
    // now-playing line as a pill in the notice look (Settings' feature-health summary: the --warn edge on a --tr-strong fill,
    // the warning glyph glowing in --warn), its words and numbers whole; it rises and fades in, and fades out; the top bar
    // keeps its height. No-glow: no glow on it or its glyph; bg-live: its fill goes translucent. It reads "Low VRAM", never
    // cut; a slot too narrow for that shows the glyph alone; the whole message is always the line's tooltip and the pill's
    // accessible name. A light theme (Latte) takes its own --warn. Screenshots
    // look-vramHold-*.png (the top bar)
    const HOLD = "Paused: low video memory — 3940 MB free, needs 4368 MB";
    const holdPage = async () => { await win.loadURL(withToken(U + "/") + "&debug"); await js(PAGE);
      for (let i = 0; i < 50 && !(await js(`!!window.liascapeDbg`)); i++) await sleep(100);
      await tab("Library"); await sleep(400); };
    const setHold = (m) => js(`window.liascapeDbg.vramHold(${JSON.stringify(m)})`);
    // the playlist bar's head, where the Library's status line is
    const barShot = async (name) => { const b = await js(`(() => { const r = document.querySelector(".playlist-bar-head").getBoundingClientRect(); return [r.left, r.top, r.width, r.height]; })()`);
      fs.writeFileSync(path.join(OUT, `look-vramHold-${name}.png`), (await win.webContents.capturePage({ x: Math.max(0, Math.round(b[0])), y: Math.max(0, Math.round(b[1]) - 8), width: Math.round(b[2]), height: Math.round(b[3]) + 16 })).toPNG()); };
    // the notice's look and fit: its pill, words, glyph, the line's tooltip, the top bar's height, whether any word is cut
    const HOLD_READ = `const p = document.querySelector(".status .st-layer:not(.out) .st-hold"), line = document.querySelector(".status [data-st=playing]:not(.out)");
      const col = (v) => { const s = document.createElement("span"); s.style.color = v; document.body.append(s); const c = getComputedStyle(s).color; s.remove(); return c; };
      const tb = document.querySelector(".playlist-bar-head").getBoundingClientRect(), st = document.querySelector(".playlist-bar-head .status").getBoundingClientRect();
      if (!p) return { pill: false, title: line?.title ?? null, text: document.querySelector(".status")?.textContent ?? "", bar: tb.height };
      const cs = getComputedStyle(p), ico = p.querySelector("svg"), b = p.getBoundingClientRect();
      const words = [...p.querySelectorAll(".st-hold-text")];
      return { pill: true, text: p.textContent, label: p.getAttribute("aria-label"), title: line?.title ?? null, bar: tb.height, warn: col("var(--warn)"),
        edge: col("color-mix(in srgb, var(--warn) 55%, transparent)"), border: cs.borderTopColor, borderW: parseFloat(cs.borderTopWidth),
        fill: cs.backgroundColor, glow: cs.boxShadow, ico: ico ? getComputedStyle(ico).color : null, icoGlow: ico ? getComputedStyle(ico).filter : null,
        cut: words.filter((w) => w.getClientRects().length && w.scrollWidth > w.clientWidth + 1).map((w) => w.textContent),
        shown: words.filter((w) => w.getClientRects().length).map((w) => w.className.replace("st-hold-", "")).join(" "),
        lines: new Set(words.filter((w) => w.getClientRects().length).map((w) => Math.round(w.getBoundingClientRect().top))).size, nWords: words.length,
        box: [b.left, b.right, b.top, b.bottom], slot: [st.left, st.right], inner: innerWidth, tbBox: [tb.top, tb.bottom] };`;
    const pillLook = (r, where) => {
      const v = [];
      if (!r.pill) return [`${where}: no notice pill on the now-playing line (it reads "${r.text}")`];
      if (r.text !== "Low VRAM") v.push(`${where}: the pill reads "${r.text}", want "Low VRAM"`);
      if (r.title !== HOLD) v.push(`${where}: the line's tooltip ${JSON.stringify(r.title)}, want the whole notice`);
      if (r.label !== HOLD) v.push(`${where}: the pill's accessible name ${JSON.stringify(r.label)}, want the whole notice`);
      if (r.cut.length) v.push(`${where}: words cut: ${JSON.stringify(r.cut)} (pill ${r.box.map((x) => x.toFixed(0)).join(",")}, slot ${r.slot.map((x) => x.toFixed(0)).join("–")})`);
      // what the slot's width has room for (index.css .st-hold's container query): the words, else the glyph alone
      const slot = r.slot[1] - r.slot[0], want = slot > 102 ? "text" : slot < 98 ? "" : null;
      if (want !== null && r.shown !== want) v.push(`${where}: a ${slot.toFixed(0)} px slot shows "${r.shown}", want "${want}"`);
      // the device scale draws a 1 px border a hair thinner
      if (!(r.borderW >= 0.9) || r.border !== r.edge) v.push(`${where}: no --warn edge (border ${r.borderW}px ${r.border}, want ${r.edge})`);
      if (r.ico !== r.warn) v.push(`${where}: the glyph isn't --warn (${r.ico} vs ${r.warn})`);
      if (/rgba\(0, 0, 0, 0\)|transparent/.test(r.fill)) v.push(`${where}: the pill has no fill (${r.fill})`);
      if (r.box[0] < -0.5 || r.box[1] > r.inner + 0.5) v.push(`${where}: the pill sticks out of the window (${r.box[0].toFixed(0)}–${r.box[1].toFixed(0)} of ${r.inner})`);
      if (r.box[2] < r.tbBox[0] - 0.5 || r.box[3] > r.tbBox[1] + 0.5) v.push(`${where}: the pill sticks out of the playlist bar's head (${r.box[2].toFixed(0)}–${r.box[3].toFixed(0)}, bar ${r.tbBox[0].toFixed(0)}–${r.tbBox[1].toFixed(0)})`);
      return v;
    };
    await cell("look:vramHold", async () => {
      const v = [], J = JSON.stringify;
      try {
        await setSettings({ glows: true, morphs: true, liveWallpaperBehindAllTabs: false });
        await resize(1400, 900); await holdPage();
        await setHold(null); await sleep(500);
        const bar0 = (await page(HOLD_READ)).bar;
        // appears: rises and fades in (in-between frames, a transform on the way)
        const smA = js(MO.SAMPLE({ pill: ".status .st-hold" }, 700));
        await sleep(50); await setHold(HOLD);
        const a = (await smA).pill;
        v.push(...MO.judge("the notice's appear", a, { appear: true, still: false, maxMs: 600 }));
        const ys = a.filter((f) => f[1] != null).map((f) => f[3]);
        if (ys.length && Math.max(...ys) - Math.min(...ys) < 0.75) v.push(`motion on: the notice only fades in, nothing rises (y ${J([...new Set(ys)])})`);
        await sleep(300);
        const on = await page(HOLD_READ);
        v.push(...pillLook(on, "1400 px"));
        if (on.pill) {
          if (on.lines !== 1) v.push(`1400 px: the notice takes ${on.lines} lines with room for one`);
          if (!on.glow || on.glow === "none") v.push(`glow on: the pill doesn't glow (${on.glow})`);
          if (!on.icoGlow || on.icoGlow === "none") v.push(`glow on: the glyph doesn't glow (${on.icoGlow})`);
        }
        if (Math.abs(on.bar - bar0) > 0.5) v.push(`1400 px: the playlist bar's head's height moved with the notice (${bar0} → ${on.bar})`);
        await barShot("mocha");
        v.push(...await warnReads(win, "vram-hold", { "the notice's words": ".st-hold-text", "the notice's glyph": ".st-hold-ico" }));
        const ng = await page(`document.documentElement.classList.add("no-glow"); await m.sleep(60); const r = (() => { ${HOLD_READ} })(); document.documentElement.classList.remove("no-glow"); return r;`);
        if (ng.glow !== "none") v.push(`no-glow: the pill still glows (${ng.glow})`);
        if (ng.icoGlow !== "none") v.push(`no-glow: the glyph still glows (${ng.icoGlow})`);
        const bl = await page(`document.documentElement.classList.add("bg-live"); await m.sleep(60); return (() => { ${HOLD_READ} })();`);
        if (bl.fill === on.fill) v.push(`bg-live: the pill's fill doesn't go translucent (${bl.fill})`);
        await barShot("mocha-bglive");
        await page(`document.documentElement.classList.remove("bg-live");`);
        // narrower: whatever the line holds, whole (never an ellipsis), on one line, the head's height kept
        const slots = [];
        for (const [w, h] of [[1280, 800], [1100, 700], [1000, 700], [860, 600], [761, 600]]) {
          await resize(w, h); await setHold(null); await sleep(450);
          const b0 = (await page(HOLD_READ)).bar;
          await setHold(HOLD); await sleep(450);
          const r = await page(HOLD_READ);
          v.push(...pillLook(r, `${w} px`));
          if (!r.pill) continue;
          if (r.lines > 1) v.push(`${w} px: the notice takes ${r.lines} lines`);
          if (Math.abs(r.bar - b0) > 0.5) v.push(`${w} px: the playlist bar's head's height moved with the notice (${b0} → ${r.bar})`);
          slots.push(r.shown);
          console.log(`        ${w} px: "${r.shown}" on ${r.lines} line(s), slot ${(r.slot[1] - r.slot[0]).toFixed(0)} px, pill ${(r.box[1] - r.box[0]).toFixed(0)}×${(r.box[3] - r.box[2]).toFixed(0)}, bar ${r.bar}`);
          await barShot(`mocha-${w}`);
        }
        // the playlist bar's head leaves the line room for the words at every width (the glyph alone is only for a line under
        // 100 px, which the head never leaves it)
        if (slots.some((f) => f !== "text")) v.push(`a window width showed the glyph alone (${J(slots)}): the head has room for the words`);
        if (!slots.length) v.push("no width showed the notice — proved nothing");
        // narrower still: the pill stays inside the window and the top bar, the whole notice the tooltip
        await resize(560, 430); await sleep(300);
        v.push(...pillLook(await page(HOLD_READ), "560 px"));
        await barShot("mocha-560");
        await resize(1400, 900); await sleep(300);
        // leaves: fades out (in-between frames)
        const smL = js(MO.SAMPLE({ pill: ".status .st-hold" }, 700));
        await sleep(50); await setHold(null);
        v.push(...MO.judge("the notice's leave", (await smL).pill, { leave: true, still: false, maxMs: 600 }));
        // a light theme: its own --warn on its own light bar
        await setSettings({ theme: "Catppuccin Latte" }); await holdPage(); await setHold(HOLD); await sleep(500);
        const lt = await page(HOLD_READ);
        v.push(...pillLook(lt, "Latte"));
        if (lt.pill && lt.warn === on.warn) v.push(`Latte: --warn is Mocha's (${lt.warn}) — proved nothing`);
        await barShot("latte");
        await resize(761, 600); await sleep(450); await barShot("latte-761"); await resize(1400, 900);
      } finally {
        await setSettings({ theme: "Catppuccin Mocha", liveWallpaperBehindAllTabs: false, glows: true });
        await win.loadURL(withToken(U + "/")); await js(PAGE); await sleep(400);
      }
      return v;
    });
    // look:vramHold:off — "Smooth window animations" off: the notice fades in and out in place (opacity only, in-between
    // frames, nothing moves)
    await cell("look:vramHold:off", async () => {
      const v = [];
      try {
        await setMotion(false); await holdPage(); await setHold(null); await sleep(400);
        const smA = js(MO.SAMPLE({ pill: ".status .st-hold" }, 600));
        await sleep(50); await setHold(HOLD);
        v.push(...MO.judge("motion off: the notice's appear", (await smA).pill, { appear: true }));
        await sleep(200);
        const smL = js(MO.SAMPLE({ pill: ".status .st-hold" }, 600));
        await sleep(50); await setHold(null);
        v.push(...MO.judge("motion off: the notice's leave", (await smL).pill, { leave: true }));
      } finally {
        await setMotion(true);
        await win.loadURL(withToken(U + "/")); await js(PAGE); await sleep(400);
      }
      return v;
    });
    // An idle page asks for no frames: a requestAnimationFrame loop that never stops (a frame counter, a "watch the box"
    // tick) makes Chromium render every refresh — 144 fps of style, layout and IntersectionObserver work, a third of a
    // core, with nothing on screen changing. CSS animations don't call rAF, so a shimmer or a spinner can't trip this.
    await cell("perf:idle", async () => {
      const v = [];
      await tab("Library"); win.webContents.sendInputEvent({ type: "mouseMove", x: 2, y: 2 }); await sleep(1500);
      await js(`(() => { window.__rafN = 0; if (!window.__rafWrapped) { const o = window.requestAnimationFrame.bind(window);
        window.requestAnimationFrame = (cb) => { window.__rafN++; return o(cb); }; window.__rafWrapped = true; } })()`);
      const d = win.webContents.debugger; if (!d.isAttached()) d.attach("1.3");
      await d.sendCommand("Performance.enable");
      const get = async () => Object.fromEntries((await d.sendCommand("Performance.getMetrics")).metrics.map((m) => [m.name, m.value]));
      const a = await get(); await sleep(3000); const b = await get();
      const raf = await js(`window.__rafN`);
      const recalc = Math.round((b.RecalcStyleCount - a.RecalcStyleCount) / 3), taskMs = Math.round(((b.TaskDuration - a.TaskDuration) / 3) * 1000);
      console.log(`        idle 3 s on Library: ${raf} rAF callbacks, ${recalc} style recalcs/s, main thread ${taskMs} ms/s`);
      if (raf > 12) v.push(`a requestAnimationFrame loop keeps running while idle (${raf} callbacks in 3 s)`);
      return v;
    });
    // Browse's placeholder cards while more pages are coming (a /browse that never answers keeps all of them up, and the
    // top bar's load bar with them). A compositor animation still costs main-thread style work in every main frame that
    // runs for another reason (Blink re-resolves each running animation then): so while the cards shimmer, nothing on the
    // page may ask for a main frame every refresh — the load bar's sweep included. Main-thread style recalcs per frame the
    // compositor drew ≤ SKEL_RECALCS_PER_FRAME; the shimmer and the load bar still sweep with motion on (transform moves,
    // pixels change) and stand still with motion off / reduced motion.
    await cell("perf:skeleton", async () => {
      const v = [];
      await setSettings({ morphs: true, previewNotHovered: ["image", "gif", "video"], liveWallpaperBehindAllTabs: false });
      const d = dbg(); await d.sendCommand("Page.enable");
      const hang = `(() => { const f = window.fetch; window.fetch = (u, o) => {
        const p = String(u).replace(/^https?:\\/\\/[^/]+/, "").split("?")[0];
        return p === "/browse" && (o?.method || "GET") === "POST" ? new Promise(() => {}) : f(u, o); }; })();`;
      const { identifier } = await d.sendCommand("Page.addScriptToEvaluateOnNewDocument", { source: BS.SHIM + hang });
      try {
        await win.loadURL(withToken(U + "/"));
        for (let i = 0; i < 100; i++) { if (await js(`document.querySelectorAll('.tab').length`) >= 3) break; await sleep(100); }
        await js(PAGE); await reducedMotion(false); await tab("Browse");
        for (let i = 0; i < 50; i++) { if (await js(`document.querySelectorAll('.skel-card').length`) >= SKEL_N) break; await sleep(100); }
        win.webContents.sendInputEvent({ type: "mouseMove", x: 2, y: 2 }); await sleep(1000);
        const st = await js(`({ n: document.querySelectorAll('.skel-card').length, bar: !!document.querySelector('.loadbar') })`);
        if (st.n < SKEL_N || !st.bar) return [`${st.n} placeholder cards on Browse (want ${SKEL_N}), load bar ${st.bar} — proved nothing`];
        // over SKEL_WINDOW ms, from Chromium's own trace (a rAF meter would force the main frames it counts): the renderer main
        // thread's style recalcs, the frames its compositor thread drew
        const evs = []; let done;
        const onMsg = (_e, m, p) => { if (m === "Tracing.dataCollected") evs.push(...p.value); else if (m === "Tracing.tracingComplete") done(); };
        d.on("message", onMsg);
        await d.sendCommand("Tracing.start", { traceConfig: { includedCategories: ["devtools.timeline", "disabled-by-default-devtools.timeline", "cc"] }, transferMode: "ReportEvents" });
        await sleep(SKEL_WINDOW);
        const complete = new Promise((res) => { done = res; });
        await d.sendCommand("Tracing.end"); await complete; d.removeListener("message", onMsg);
        const names = {}; for (const e of evs) if (e.name === "thread_name") names[`${e.pid}:${e.tid}`] = e.args.name;
        const runs = {}; for (const e of evs) { const k = `${e.pid}:${e.tid}`; if (names[k] === "CrRendererMain" && e.name === "RunTask" && e.dur) runs[k] = (runs[k] ?? 0) + e.dur; }
        const main = Object.entries(runs).sort((a, b) => b[1] - a[1])[0]?.[0];
        const pid = main?.split(":")[0];
        const recalcs = evs.filter((e) => `${e.pid}:${e.tid}` === main && e.name === "UpdateLayoutTree" && e.ph === "X");
        const styled = recalcs.reduce((s, e) => s + (e.args?.elementCount ?? 0), 0);
        const comp = evs.filter((e) => String(e.pid) === pid && names[`${e.pid}:${e.tid}`] === "Compositor");
        const draws = comp.filter((e) => e.name === SKEL_DRAW_EVENT && e.ph === "X").length;
        console.log(`        ${st.n} placeholder cards + the load bar, ${SKEL_WINDOW} ms: the compositor drew ${draws} frames; the main thread ran ${recalcs.length} style recalcs (${draws ? (recalcs.length / draws).toFixed(2) : "-"} per frame), restyling ${styled} elements (${draws ? (styled / draws).toFixed(1) : "-"} per frame)`);
        if (draws < SKEL_WINDOW / 1000 * 20) {
          const top = {}; for (const e of comp) top[e.name] = (top[e.name] ?? 0) + 1;
          return [`the compositor drew ${draws} frames in ${SKEL_WINDOW} ms — proved nothing (its events: ${Object.entries(top).sort((a, b) => b[1] - a[1]).slice(0, 8).map(([k, c]) => `${k}×${c}`).join(", ")})`];
        }
        if (recalcs.length / draws > SKEL_RECALCS_PER_FRAME) v.push(`the main thread restyles while the placeholders shimmer: ${recalcs.length} style recalcs (${styled} elements) over ${draws} frames (≤ ${SKEL_RECALCS_PER_FRAME} per frame: something animates on the main thread)`);
        // the look: the first placeholder's shimmer (its transform + pixels) and the load bar's sweep, sampled SKEL_GAP ms apart
        const look = async () => {
          const r = await js(`(() => { const e = document.querySelector(".skel-card .skel"); const b = e.getBoundingClientRect(); const bar = document.querySelector(".loadbar");
            return { x: Math.round(b.x), y: Math.round(b.y), w: Math.round(b.width), h: Math.round(b.height), t: getComputedStyle(e, "::after").transform,
              bar: bar ? getComputedStyle(bar, "::before").transform : null }; })()`);
          const img = await win.webContents.capturePage({ x: r.x + 2, y: r.y + 2, width: r.w - 4, height: r.h - 4 });
          return { t: r.t, bar: r.bar, px: img.toBitmap() };
        };
        const sweep = async () => {
          const a = await look(); await sleep(SKEL_GAP); const b = await look();
          let diff = 0; for (let i = 0; i < Math.min(a.px.length, b.px.length); i++) if (Math.abs(a.px[i] - b.px[i]) > 2) diff++;
          return { moved: a.t !== b.t, diff, a: a.t, b: b.t, barMoved: a.bar !== b.bar, bar: `${a.bar} → ${b.bar}` };
        };
        const s1 = await sweep(); await shot("perf-skeleton-on");
        console.log(`        motion on: shimmer ${s1.a} → ${s1.b}, ${s1.diff} pixel bytes changed; load bar ${s1.bar}`);
        if (!s1.moved || s1.diff < SKEL_PX_MIN) v.push(`motion on: the shimmer doesn't sweep (transform ${s1.a} → ${s1.b}, ${s1.diff} pixel bytes changed)`);
        if (!s1.barMoved) v.push(`motion on: the load bar's layer doesn't sweep (transform ${s1.bar})`);
        for (const mode of ["off", "reduced"]) {
          if (mode === "off") await setMotion(false); else { await setMotion(true); await reducedMotion(true); }
          await tab("Browse"); await sleep(500);
          const s = await sweep(); await shot(`perf-skeleton-${mode}`);
          console.log(`        motion ${mode}: shimmer ${s.a} → ${s.b}, ${s.diff} pixel bytes changed; load bar ${s.bar}`);
          if (s.moved || s.diff) v.push(`motion ${mode}: the shimmer still moves (transform ${s.a} → ${s.b}, ${s.diff} pixel bytes changed)`);
          if (s.barMoved) v.push(`motion ${mode}: the load bar still sweeps (transform ${s.bar})`);
        }
      } finally {
        await reducedMotion(false); await setMotion(true);
        await d.sendCommand("Page.removeScriptToEvaluateOnNewDocument", { identifier });
        await win.loadURL(withToken(U + "/"));
        for (let i = 0; i < 100; i++) { if (await js(`document.querySelectorAll('.tab').length`) >= 3) break; await sleep(100); }
        await js(PAGE); await sleep(800);
      }
      return v;
    });
    // tabs:browse — Browse is built on each visit, its list kept in the store: back on it, the list (no request) shows at the
    // offset it was left at, exact from the first frame it paints and still in every frame after (the rows scrolled past
    // and the ones skipped hold their size), with motion on and off; a wheel notch then glides on from there and the arrows
    // move the focus from the focused card (in view, no jump). Another search, filter or source starts its list at the top,
    // and a switch away and back keeps it there. A stubbed Workshop source (BR_STUB) with BR_PAGES pages of BR_PER_PAGE.
    await cell("tabs:browse", async () => {
      const v = [];
      makeBrowseThumbs();
      await resize(1400, 900);
      const srcs = (await http("GET", "/sources")).json;
      const ws = srcs.find((s) => s.supportsTagFilter && s.available);
      if (!ws) return ["no available Workshop source (supportsTagFilter) in /sources — proved nothing"];
      const ls0 = await js(`({ on: localStorage.getItem("liascape.browseOn"), only: localStorage.getItem("liascape.browseOnly"), bf: localStorage.getItem("liascape.browseFilter") })`);
      const d = dbg(); await d.sendCommand("Page.enable");
      const { identifier } = await d.sendCommand("Page.addScriptToEvaluateOnNewDocument", { source: BS.SHIM + BR_STUB() });
      const at = () => page(BR_AT);
      const posts = () => js(`window.__br.length`);
      const same = (a, b) => a && b && a.id === b.id && Math.abs(a.top - b.top) <= BR_TOL && Math.abs(a.y - b.y) <= BR_TOL;
      const show = (a) => a ? `${a.top.toFixed(1)} px, "${a.id}" at ${a.y?.toFixed(1)} px, ${a.n} cards` : "no grid";
      // scroll through the list until BR_LOADED cards came in (the infinite scroll's sentinel asks for each page), then to an
      // offset deep in it that isn't a row boundary
      const deep = async (frac) => {
        for (let i = 0; i < 60 && (await at())?.n < BR_LOADED; i++) { await page(`const sc = document.querySelector(".app > .scroll:not(.lib-scroll)"); sc.scrollTop = sc.scrollHeight;`); await sleep(250); }
        await page(`const sc = document.querySelector(".app > .scroll:not(.lib-scroll)"); sc.scrollTop = Math.round(${frac} * (sc.scrollHeight - sc.clientHeight)) + 37;`);
        for (let i = 0; i < 40 && (await js(`!!document.querySelector(".loadbar")`)); i++) await sleep(100);
        await sleep(700);
        return at();
      };
      // leave for the Library and come back by the Browse tab, the grid watched from the first frame the page paints
      const roundTrip = async (what, s0) => {
        const n0 = await posts();
        await tab("Library");
        await js(BR_WATCH); await page(`m.byText(".tab", "Browse").click();`); await sleep(1500);
        const { f, s } = await js(`({ f: window.__brf, s: window.__brs })`);
        const n1 = await posts(), s1 = await at();
        console.log(`        ${what}: left at ${show(s0)}; first frame back ${show(f)}; settled ${show(s1)}; ${n1 - n0} /browse requests`);
        if (n1 !== n0) v.push(`${what}: ${n1 - n0} /browse request(s) on the way back (the kept list loads again)`);
        if (!f) { v.push(`${what}: the watcher saw no Browse grid paint — proved nothing`); return s1; }
        if (!same(f, s0)) v.push(`${what}: the first frame back shows ${show(f)}, not where it was left (${show(s0)})`);
        const moved = s.findIndex((x) => !same(x, f));
        if (moved >= 0) v.push(`${what}: the grid moved ${moved + 1} frames after it showed: ${show(s[moved])} (first frame ${show(f)})`);
        if (s1?.n !== s0.n) v.push(`${what}: ${s1?.n} cards back, ${s0.n} were loaded`);
        return s1;
      };
      try {
        await win.loadURL(withToken(U + "/"));
        for (let i = 0; i < 100; i++) { if (await js(`document.querySelectorAll('.tab').length`) >= 3) break; await sleep(100); }
        await js(PAGE); await reducedMotion(false);
        await tab("Browse");
        await page(`await ${BS.only(JSON.stringify(ws.name))};`);
        for (let i = 0; i < 60 && !((await at())?.n >= BR_PER_PAGE); i++) await sleep(100);
        win.webContents.sendInputEvent({ type: "mouseMove", x: 2, y: 2 });
        // a jump to the end of the list (End, the scrollbar dragged down) lands among the placeholders, past the first one:
        // the next pages come, and the loading stops once real cards fill the view (the placeholders stay below: more remain)
        const settle = async () => { let n = await posts();
          for (let i = 0; i < 40; i++) { await sleep(300); const k = await posts(); if (k === n && !(await js(`!!document.querySelector(".loadbar")`))) return; n = k; } };
        await settle();
        const j0 = await page(`const sc = document.querySelector(".app > .scroll:not(.lib-scroll)"), sk = sc.querySelector(".skel-card"); if (!sk) return null;
          sc.scrollTop = sc.scrollHeight; return { n: sc.querySelectorAll(".card:not(.skel-card)").length, past: sc.getBoundingClientRect().top - sk.getBoundingClientRect().bottom };`);
        const jp = await posts(); await settle();
        const j1 = await page(`const sc = document.querySelector(".app > .scroll:not(.lib-scroll)"); return { n: sc.querySelectorAll(".card:not(.skel-card)").length, skel: sc.querySelectorAll(".skel-card").length };`);
        console.log(`        jump to the end: ${j0 ? `${j0.n} cards, the first placeholder ${j0.past.toFixed(0)} px above the view` : "no placeholders"} → ${j1.n} cards (${(await posts()) - jp} /browse requests), ${j1.skel} placeholders left`);
        if (!j0 || j0.past <= BR_MARGIN + 100) v.push(`jump to the end: ${j0 ? `the first placeholder was only ${j0.past.toFixed(0)} px above the view` : "no placeholders"} (want > ${BR_MARGIN + 100}) — proved nothing`);
        else if (j1.n <= j0.n) v.push(`jump to the end: still ${j1.n} cards — the placeholders in view never asked for the next page`);
        else if (!j1.skel) v.push(`jump to the end: it loaded to the list's end (${j1.n} cards) — the view followed the placeholders down as each page landed`);
        // kept: a deep offset comes back exact, nothing requested
        const s0 = await deep(0.55);
        if (!s0 || s0.n < BR_LOADED || s0.top < 1500) return [...v, `couldn't scroll the stubbed list deep (${show(s0)}; want ≥ ${BR_LOADED} cards, ≥ 1500 px) — proved nothing`];
        await roundTrip("motion on", s0);
        // a notch after the return glides on from the kept offset (the smooth scroll bound to the rebuilt grid)
        const g = await page(`const sc = document.querySelector(".app > .scroll:not(.lib-scroll)"); const b = sc.getBoundingClientRect();
          window.__wdp = null; sc.addEventListener("wheel", (e) => { window.__wdp = e.defaultPrevented; }, { once: true });
          return { x: Math.round(b.x + 12), y: Math.round(b.y + b.height / 2), top: sc.scrollTop };`);
        win.webContents.sendInputEvent({ type: "mouseMove", x: g.x, y: g.y }); await sleep(200);
        win.webContents.sendInputEvent({ type: "mouseWheel", x: g.x, y: g.y, canScroll: true, deltaX: 0, deltaY: -120, wheelTicksX: 0, wheelTicksY: -1, hasPreciseScrollingDeltas: false });
        await sleep(250); const g1 = await at(); await sleep(1200); const g2 = await at();
        console.log(`        notch after the return: ${g.top.toFixed(1)} → ${g1.top.toFixed(1)} (250 ms) → ${g2.top.toFixed(1)} px, cancelled ${await js("window.__wdp")}`);
        if (!(await js("window.__wdp"))) v.push("after the return a wheel notch wasn't taken by the smooth scroll (not cancelled)");
        if (!(g1.top > g.top + 20 && g2.top > g1.top + 5)) v.push(`after the return a notch doesn't glide on from ${g.top.toFixed(1)} px: ${g1.top.toFixed(1)} → ${g2.top.toFixed(1)} px`);
        // the arrows from a focused card: a right-click on a card in the middle of the view (the item sidebar opens), → steps on
        await sleep(400);
        const c = await page(`const sc = document.querySelector(".app > .scroll:not(.lib-scroll)"); const r = sc.getBoundingClientRect();
          const cs = [...sc.querySelectorAll(".card:not(.skel-card)")]; const k = cs.findIndex((e) => { const b = e.getBoundingClientRect(); return b.y > r.y + r.height * 0.3; });
          const b = cs[k].querySelector(".thumb-wrap").getBoundingClientRect();
          return { x: Math.round(b.x + b.width / 2), y: Math.round(b.y + b.height / 2), id: cs[k].querySelector("[data-title]").dataset.title, next: cs[k + 1]?.querySelector("[data-title]").dataset.title };`);
        await clickAt(c, "right"); await sleep(900);
        const k0 = await at();
        win.webContents.sendInputEvent({ type: "keyDown", keyCode: "Right" }); win.webContents.sendInputEvent({ type: "keyUp", keyCode: "Right" }); await sleep(600);
        const k1 = await at();
        const inView = await page(`const sc = document.querySelector(".app > .scroll:not(.lib-scroll)"); const r = sc.getBoundingClientRect(); const e = sc.querySelector(".card.focused");
          if (!e) return false; const b = e.getBoundingClientRect(); return b.y >= r.y - 1 && b.bottom <= r.bottom + 1;`);
        console.log(`        arrows: right-click "${c.id}" → focused "${k0.focused}" at ${k0.top.toFixed(1)} px; → "${k1.focused}" at ${k1.top.toFixed(1)} px, in view ${inView}`);
        if (k0.focused !== c.id) v.push(`a right-click on "${c.id}" after the return focused "${k0.focused}" — the arrows proved nothing`);
        else if (k1.focused !== c.next) v.push(`→ after the return focused "${k1.focused}", not the next card "${c.next}"`);
        if (!inView || Math.abs(k1.top - k0.top) > 400) v.push(`→ after the return: the focused card ${inView ? "is in view" : "is out of view"}, the grid went ${k0.top.toFixed(1)} → ${k1.top.toFixed(1)} px`);
        // with the item sidebar docked (the grid one column narrower): kept too
        await roundTrip("sidebar open", k1);
        win.webContents.sendInputEvent({ type: "keyDown", keyCode: "Escape" }); win.webContents.sendInputEvent({ type: "keyUp", keyCode: "Escape" }); await sleep(700);
        // another list starts at its top, and stays there across a switch: a search, a filter, another source (`kept`: one
        // the source answered lately shows with no request, so the new list showing is the proof the switch happened)
        const fresh = async (what, act, undo, kept = false) => {
          const s1 = await deep(0.5);
          if (!(s1?.top > 500)) { v.push(`${what}: couldn't scroll deep first (${show(s1)}) — proved nothing`); return; }
          const n0 = await posts();
          await page(act);
          for (let i = 0; i < 40 && (await posts()) === n0 && (!kept || (await at())?.id === s1.id); i++) await sleep(100);
          await sleep(900);
          const s2 = await at();
          console.log(`        ${what}: ${show(s1)} → ${show(s2)}`);
          if ((await posts()) === n0 && (!kept || s2?.id === s1.id)) v.push(`${what}: ${kept ? "the list didn't change" : "no /browse request"} — proved nothing`);
          else if (!s2 || s2.top !== 0) v.push(`${what}: the new list shows at ${s2?.top} px, not at its top`);
          await tab("Library"); await tab("Browse"); await sleep(300);
          const s3 = await at();
          if (!s3 || s3.top !== 0) v.push(`${what}: after a switch away and back the new list shows at ${s3?.top} px (the old list's offset came back)`);
          if (undo) { await page(undo); await sleep(1200); }
        };
        const setQ = (q) => `const i = document.querySelector("input.search"); Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value").set.call(i, ${JSON.stringify(q)}); i.dispatchEvent(new Event("input", { bubbles: true }));`;
        await fresh("search", setQ("probe"), setQ(""));
        // the item sidebar's round trip closed the filter panel (one right-hand panel at a time): its toggle brings it back
        await page(`const t = document.querySelector("[data-sortsplit] [data-wf-toggle]"); if (t?.getAttribute("aria-expanded") === "false") { t.click(); await m.sleep(500); }`);
        const tagged = await page(`const r = [...document.querySelectorAll(".wf-col:not(.closing) .wf-row[data-wf-tag]")].find((x) => !x.dataset.wfTag.startsWith("@") && x.querySelector(".wf-name")?.offsetParent); return r ? r.dataset.wfTag : null;`);
        if (!tagged) v.push("no filter row in the docked filter column — the filter case proved nothing");
        else {
          const name = `[...document.querySelectorAll(".wf-col:not(.closing) .wf-row")].find((r) => r.dataset.wfTag === ${JSON.stringify(tagged)}).querySelector(".wf-name").click();`;
          await fresh(`filter (${tagged})`, name, name);
        }
        const other = srcs.find((s) => s.available && s.index !== ws.index);
        if (!other) v.push("no second available source — the source case proved nothing");
        else await fresh(`source (${other.name})`, `await ${BS.only(JSON.stringify(other.name))};`, `await ${BS.only(JSON.stringify(ws.name))};`, true);
        // motion off: kept the same way, and the notch scrolls natively from there
        await setMotion(false); await tab("Browse");
        for (let i = 0; i < 60 && !((await at())?.n >= BR_PER_PAGE); i++) await sleep(100);
        const m0 = await deep(0.6);
        if (!m0 || m0.top < 1500) v.push(`motion off: couldn't scroll deep (${show(m0)}) — proved nothing`);
        else await roundTrip("motion off", m0);
      } finally {
        await setMotion(true);
        await d.sendCommand("Page.removeScriptToEvaluateOnNewDocument", { identifier });
        await js(`(() => { const r = (k, x) => x == null ? localStorage.removeItem(k) : localStorage.setItem(k, x);
          r("liascape.browseOn", ${JSON.stringify(ls0.on)}); r("liascape.browseOnly", ${JSON.stringify(ls0.only)}); r("liascape.browseFilter", ${JSON.stringify(ls0.bf)}); })()`);
        await win.loadURL(withToken(U + "/"));
        for (let i = 0; i < 100; i++) { if (await js(`document.querySelectorAll('.tab').length`) >= 3) break; await sleep(100); }
        await js(PAGE); await sleep(800);
      }
      return v;
    });
    // browse:locate* — Browse's locate button (components/LocateButton.tsx BrowseLocate) on the stubbed paged Workshop source:
    // it glides the grid to the card whose sidebar is open and spotlights it in the accent; disabled with nothing selected or
    // with the selected card out of the shown list; motion off / reduced it jumps and the spotlight only fades
    const LOC_CELLS = ["browse:locate", "browse:locate:disabled", "browse:locate:noglow", "browse:locate:off", "browse:locate:reduced"];
    if (!ONLY || LOC_CELLS.some((n) => ONLY.test(n))) {
      makeBrowseThumbs();
      await resize(1400, 900);
      const srcs = (await http("GET", "/sources")).json;
      const ws = srcs.find((s) => s.supportsTagFilter && s.available);
      const ls0 = await js(`({ on: localStorage.getItem("liascape.browseOn"), only: localStorage.getItem("liascape.browseOnly"), bf: localStorage.getItem("liascape.browseFilter") })`);
      const d = dbg(); await d.sendCommand("Page.enable");
      const { identifier } = await d.sendCommand("Page.addScriptToEvaluateOnNewDocument", { source: BS.SHIM + BR_STUB() });
      const J = JSON.stringify;
      const SC = `document.querySelector(".br-scroll")`;
      const btn = () => page(`const b = document.querySelector('[data-go-playing="browse"]'); if (!b) return null; const r = b.getBoundingClientRect(), s = b.querySelector("svg");
        return { dis: b.disabled, title: b.title, label: b.getAttribute("aria-label"), x: Math.round(r.x + r.width / 2), y: Math.round(r.y + r.height / 2),
          rot: getComputedStyle(s).rotate, bs: getComputedStyle(b).boxShadow, f: getComputedStyle(s).filter, bg: getComputedStyle(b).backgroundColor, op: getComputedStyle(b).opacity,
          sib: (() => { const x = document.querySelector(".topbar > .tb-refresh"); return x ? getComputedStyle(x).backgroundColor : null; })() };`);
      const hoverBtn = async () => { const b = await btn(); win.webContents.sendInputEvent({ type: "mouseMove", x: b.x, y: b.y }); await sleep(700); const r = await btn(); win.webContents.sendInputEvent({ type: "mouseMove", x: 700, y: 880 }); await sleep(400); return r; };
      const pressBtn = async () => { const b = await btn(); win.webContents.sendInputEvent({ type: "mouseMove", x: b.x, y: b.y }); await sleep(60); await clickAt(b); };
      // the card LOC_PICK of the loaded list, brought into view and right-clicked (its sidebar opens); then the grid back at its top
      const LOC_PICK = 70;
      const focusCard = async () => {
        const c = await page(`const sc = ${SC}; const cs = [...sc.querySelectorAll(".card:not(.skel-card)")]; const e = cs[${LOC_PICK}]; if (!e) return null;
          e.scrollIntoView({ block: "center" }); await m.sleep(400); const b = e.querySelector(".thumb-wrap").getBoundingClientRect();
          return { x: Math.round(b.x + b.width / 2), y: Math.round(b.y + b.height / 2), id: e.querySelector("[data-title]").dataset.title };`);
        if (!c) return null;
        win.webContents.sendInputEvent({ type: "mouseMove", x: c.x, y: c.y }); await sleep(100);
        await clickAt(c, "right"); await sleep(900);
        win.webContents.sendInputEvent({ type: "mouseMove", x: 700, y: 880 }); await sleep(200);
        const f = await page(`return ${SC}.querySelector(".card.focused [data-title]")?.dataset.title ?? null;`);
        return f === c.id ? c.id : null;
      };
      const away = () => page(`const sc = ${SC}; sc.scrollTop = 0; await m.sleep(400); const e = sc.querySelector(".card.focused"), s = sc.getBoundingClientRect(), b = e?.getBoundingClientRect();
        return { top: sc.scrollTop, offView: !!b && (b.top > s.bottom || b.bottom < s.top) };`);
      // per frame from before the click: the grid's offset, the spotlight's layers (as probe-sidebar look:locator reads them)
      const SAMPLE_LOC = (ms) => `(() => new Promise((res) => { const sc = ${SC}, t0 = performance.now();
        const out = { tops: [], seen: null, edge: null, gone: null, dim: 0, rings: 0, scale: 1, glow: false, tone: false, still: false, outline: null, fo: [], np: [] };
        const f = () => { const t = performance.now() - t0; out.tops.push(+sc.scrollTop.toFixed(1)); const fx = document.querySelector(".locate-fx");
          if (fx) { if (out.seen == null) out.seen = Math.round(t); out.still = fx.classList.contains("still"); out.tone = out.tone || fx.classList.contains("lfx-focus");
            const d = fx.querySelector(".lfx-dim"); if (d) out.dim = Math.max(out.dim, +getComputedStyle(d).opacity);
            if (fx.querySelector(".lfx-edge") && out.edge == null) out.edge = Math.round(t);
            const rs = [...fx.querySelectorAll(".lfx-ring")]; out.rings = Math.max(out.rings, rs.length);
            for (const r of rs) { const tf = getComputedStyle(r).transform; if (tf && tf !== "none") { const mm = new DOMMatrix(tf); out.scale = Math.max(out.scale, mm.a, mm.d); } }
            if (fx.querySelector(".lfx-glow")) out.glow = true;
            out.fo.push(+(+getComputedStyle(fx).opacity).toFixed(3)); for (const p of ${MO.OPACITY_ONLY}(fx)) if (!out.np.includes(p)) out.np.push(p);
            const el = document.querySelector(".locate-flash"); if (el) out.outline = getComputedStyle(el).outlineColor; }
          else if (out.seen != null && out.gone == null) out.gone = Math.round(t);
          if (t < ${ms}) requestAnimationFrame(f); else {
            const e = sc.querySelector(".card.focused"), s = sc.getBoundingClientRect(), b = e?.getBoundingClientRect();
            out.off = b ? +((b.top + b.height / 2) - (s.top + s.height / 2)).toFixed(1) : null; out.room = sc.scrollHeight - sc.clientHeight;
            out.acc = (() => { const x = document.createElement("div"); x.style.color = "var(--accent)"; document.body.appendChild(x); const c = getComputedStyle(x).color; x.remove(); return c; })();
            out.left = !!document.querySelector(".locate-fx, .locate-flash"); res(out); } };
        requestAnimationFrame(f); }))()`;
      // one locate: focused card off view at the grid's top, a real click on the button, shots mid-glide / mid-ripple / after
      const locate = async (tag) => {
        const a = await away();
        if (!a.offView) return { err: `the focused card is in view at the grid's top — the glide proved nothing` };
        const p = js(SAMPLE_LOC(2800));
        await sleep(30); await pressBtn();
        // the pointer off the button (onto the bar's empty middle), so the shots show it at rest
        const tb = await page(`const r = document.querySelector(".topbar > .spacer").getBoundingClientRect(); return { x: Math.round(r.x + r.width / 2), y: Math.round(r.y + r.height / 2) };`);
        win.webContents.sendInputEvent({ type: "mouseMove", x: tb.x, y: tb.y });
        await sleep(110); await shot(`browse-locate-${tag}-glide`);
        await sleep(800); await shot(`browse-locate-${tag}-ripple`);
        await sleep(350); await shot(`browse-locate-${tag}-hold`);
        const r = await p;
        await shot(`browse-locate-${tag}-end`);
        const t0 = r.tops[0], t1 = r.tops.at(-1);
        r.mid = r.tops.filter((x) => x > Math.min(t0, t1) + 0.05 * Math.abs(t1 - t0) && x < Math.max(t0, t1) - 0.05 * Math.abs(t1 - t0)).length;
        r.from = t0; r.to = t1; delete r.tops;
        console.log(`        ${tag}: ${J({ ...r, fo: MO.brief(r.fo.map((x) => [0, x])) })}`);
        return r;
      };
      // what every locate must show: the grid lands with the card centred, the accent spotlight came and went
      const landed = (v, tag, r, { glow = true, motion = true } = {}) => {
        if (r.err) { v.push(`${tag}: ${r.err}`); return; }
        if (!(r.to > r.from + 200)) v.push(`${tag}: the grid didn't travel to the card (${r.from} → ${r.to} px)`);
        else if (r.off == null || (Math.abs(r.off) > 2 && r.to < r.room - 1)) v.push(`${tag}: the card ended ${r.off} px off the grid's middle`);
        if (r.seen == null) { v.push(`${tag}: no spotlight`); return; }
        if (!r.tone) v.push(`${tag}: the spotlight isn't the focus tone (.lfx-focus)`);
        if (r.outline !== r.acc) v.push(`${tag}: the card's outline is ${r.outline}, not the accent ${r.acc}`);
        if (r.edge == null) v.push(`${tag}: the spotlight never revealed the card (no edge)`);
        if (r.gone == null || r.left) v.push(`${tag}: the spotlight never went away`);
        if (r.dim < 0.8) v.push(`${tag}: the rest never dimmed (${r.dim})`);
        if (glow !== r.glow) v.push(`${tag}: glow layer ${r.glow}, want ${glow}`);
        if (motion) {
          if (r.mid < 3) v.push(`${tag}: the grid jumped (${r.mid} in-between frames, want ≥ 3)`);
          if (r.rings < 3 || r.scale < 1.05) v.push(`${tag}: no rippling rings (${r.rings}, scale ${r.scale})`);
          if (r.edge != null && r.gone != null && (r.gone - r.edge > 2000 || r.gone - r.edge < 1000)) v.push(`${tag}: shown ${r.gone - r.edge} ms after arrival (1–2 s)`);
        } else {
          if (r.mid > 1) v.push(`${tag}: the grid glided (${r.mid} in-between frames; motion off jumps)`);
          if (!r.still || r.np.length || r.scale > 1.001) v.push(`${tag}: the spotlight moves (still ${r.still}, animates ${J(r.np)}, ring scale ${r.scale})`);
          const fi = r.fo.findIndex((x) => x >= 0.95), fl = r.fo.findLastIndex((x) => x >= 0.95);
          if (!r.fo.slice(0, Math.max(0, fi)).some((x) => x > 0.02 && x < 0.95)) v.push(`${tag}: it popped in (${J(r.fo.slice(0, 4))})`);
          if (!r.fo.slice(fl + 1).some((x) => x > 0.02 && x < 0.95)) v.push(`${tag}: it popped out (${J(r.fo.slice(-4))})`);
          if (r.edge != null && r.gone != null && (r.gone - r.edge > 1600 || r.gone - r.edge < 900)) v.push(`${tag}: shown ${r.gone - r.edge} ms (~1.2 s)`);
        }
      };
      let ready = null;
      try {
        if (ws) {
          await win.loadURL(withToken(U + "/"));
          for (let i = 0; i < 100; i++) { if (await js(`document.querySelectorAll('.tab').length`) >= 3) break; await sleep(100); }
          await js(PAGE); await reducedMotion(false);
          await tab("Browse");
          await page(`await ${BS.only(J(ws.name))};`);
          for (let i = 0; i < 60 && !((await page(BR_AT))?.n >= BR_PER_PAGE); i++) await sleep(100);
          for (let i = 0; i < 40 && (await page(BR_AT))?.n < 2 * BR_PER_PAGE + 10; i++) { await page(`const sc = ${SC}; sc.scrollTop = sc.scrollHeight;`); await sleep(300); }
          ready = (await page(BR_AT))?.n > LOC_PICK + 10;
        }
        await cell("browse:locate", async () => {
          if (!ready) return [`no stubbed Workshop list of > ${LOC_PICK + 10} cards (${ws ? "loaded too few" : "no Workshop source"}) — proved nothing`];
          const v = [];
          const id = await focusCard();
          if (!id) return ["a right-click didn't focus the card — proved nothing"];
          const b = await btn();
          if (!b || b.dis) return [`with "${id}" selected the button is ${b ? "disabled" : "missing"}`];
          if (b.label !== "Go to the selected wallpaper" || b.title !== "Show the selected wallpaper") v.push(`label "${b.label}", title "${b.title}"`);
          // the crosshair's hold: a quarter turn while hovered, glowing like the Library's
          const h = await hoverBtn();
          if (h.rot !== "90deg") v.push(`hovered, the crosshair isn't held a quarter turn (rotate ${h.rot})`);
          if (!/drop-shadow/.test(h.f) || h.bs === "none") v.push(`hovered, no glow (svg filter ${h.f}, box-shadow ${h.bs})`);
          if (b.bg !== b.sib) v.push(`its fill ${b.bg} ≠ the Refresh chip's ${b.sib}`);
          landed(v, "motion on", await locate("on"));
          // the other way: from the list's end back up
          await page(`const sc = ${SC}; sc.scrollTop = sc.scrollHeight; await m.sleep(500);`);
          const p = js(SAMPLE_LOC(2400)); await sleep(30); await pressBtn(); const r = await p;
          console.log(`        from below: ${r.tops[0]} → ${r.tops.at(-1)} px, card ${r.off} px off the middle`);
          if (!(r.tops.at(-1) < r.tops[0] - 200) || Math.abs(r.off) > 2) v.push(`from below: ${r.tops[0]} → ${r.tops.at(-1)} px, the card ${r.off} px off the middle`);
          return v;
        });
        await cell("browse:locate:noglow", async () => {
          if (!ready) return ["no stubbed Workshop list — proved nothing"];
          const v = [];
          if (!(await page(`return !!${SC}.querySelector(".card.focused");`)) && !(await focusCard())) return ["no focused card — proved nothing"];
          await page(`document.documentElement.classList.add("no-glow");`);
          try {
            const h = await hoverBtn();
            if (h.rot !== "90deg") v.push(`no-glow: the crosshair's hold is gone (rotate ${h.rot})`);
            if (h.f !== "none" || /rgba?\([^)]*\) 0px 0px [1-9]/.test(h.bs)) v.push(`no-glow: hovered it still glows (svg filter ${h.f}, box-shadow ${h.bs})`);
            landed(v, "no-glow", await locate("noglow"), { glow: false });
          } finally { await page(`document.documentElement.classList.remove("no-glow");`); }
          // under the live wallpaper the chip keeps its siblings' fill
          await page(`document.documentElement.classList.add("bg-live");`);
          try {
            const b = await btn(); await shot("browse-locate-bglive");
            if (b.bg !== b.sib || +b.op < 0.99) v.push(`bg-live: fill ${b.bg} vs the Refresh chip's ${b.sib}, opacity ${b.op}`);
          } finally { await page(`document.documentElement.classList.remove("bg-live");`); }
          return v;
        });
        for (const mode of ["off", "reduced"]) {
          await cell(`browse:locate:${mode}`, async () => {
            if (!ready) return ["no stubbed Workshop list — proved nothing"];
            const v = [];
            try {
              if (mode === "off") { await setMotion(false); await tab("Browse"); } else await reducedMotion(true);
              await sleep(400);
              if (!(await page(`return !!${SC}.querySelector(".card.focused");`)) && !(await focusCard())) return ["no focused card — proved nothing"];
              const h = await hoverBtn();
              // the hold stands still with motion off (index.css § icon motion, :root.no-motion)
              if (h.rot !== "none" && h.rot !== "0deg") v.push(`motion ${mode}: hovered, the crosshair turns (${h.rot})`);
              landed(v, `motion ${mode}`, await locate(mode), { motion: false });
            } finally { if (mode === "off") { await setMotion(true); await tab("Browse"); } else await reducedMotion(false); }
            return v;
          });
        }
        await cell("browse:locate:disabled", async () => {
          if (!ready) return ["no stubbed Workshop list — proved nothing"];
          const v = [];
          // nothing selected: disabled, says why, never holds or glows on hover, a click does nothing
          win.webContents.sendInputEvent({ type: "keyDown", keyCode: "Escape" }); win.webContents.sendInputEvent({ type: "keyUp", keyCode: "Escape" }); await sleep(800);
          const b = await btn();
          if (!b?.dis || b.title !== "No wallpaper selected") v.push(`nothing selected: disabled ${b?.dis}, title "${b?.title}"`);
          const h = await hoverBtn();
          if (h.rot !== "none" && h.rot !== "0deg") v.push(`nothing selected: hovered, the crosshair turns (${h.rot})`);
          await pressBtn(); await sleep(300);
          if (await js(`!!document.querySelector(".locate-fx")`)) v.push("nothing selected: a click still spotlit something");
          await shot("browse-locate-disabled");
          // the selected card out of the shown list (a search replaced it; the sidebar keeps its copy): disabled, says why
          const id = await focusCard();
          if (!id) { v.push("couldn't focus a card for the search case — proved nothing"); return v; }
          if ((await btn()).dis) v.push("a focused card in the list, yet the button is disabled");
          await page(`const i = document.querySelector("input.search"); Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value").set.call(i, "probe"); i.dispatchEvent(new Event("input", { bubbles: true }));`);
          await sleep(1800);
          const s = await page(`return { side: !!document.querySelector('.side-panel[data-side="browse"]:not(.closing)'), inList: !!${SC}.querySelector(".card.focused") };`);
          const b2 = await btn();
          console.log(`        "${id}" after a search: ${J(s)}, button ${J({ dis: b2.dis, title: b2.title })}`);
          if (s.inList) v.push(`the search kept "${id}" in the list — the out-of-list case proved nothing`);
          else if (!b2.dis || b2.title !== "The selected wallpaper isn't in this list") v.push(`selected card out of the list: disabled ${b2.dis}, title "${b2.title}"`);
          await shot("browse-locate-notInList");
          await page(`const i = document.querySelector("input.search"); Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value").set.call(i, ""); i.dispatchEvent(new Event("input", { bubbles: true }));`);
          await sleep(1200);
          return v;
        });
      } finally {
        await setMotion(true); await reducedMotion(false);
        await d.sendCommand("Page.removeScriptToEvaluateOnNewDocument", { identifier });
        await js(`(() => { const r = (k, x) => x == null ? localStorage.removeItem(k) : localStorage.setItem(k, x);
          r("liascape.browseOn", ${J(ls0.on)}); r("liascape.browseOnly", ${J(ls0.only)}); r("liascape.browseFilter", ${J(ls0.bf)}); })()`);
        await win.loadURL(withToken(U + "/"));
        for (let i = 0; i < 100; i++) { if (await js(`document.querySelectorAll('.tab').length`) >= 3) break; await sleep(100); }
        await js(PAGE); await sleep(800);
      }
    }
    // An app, not a page: Ctrl+A (or a drag) highlights none of the chrome; what you type and the text worth copying stays
    // selectable. Reads what the user would see: the live selection's text after selectAll, and computed user-select.
    await cell("select:chrome", async () => {
      const v = [];
      await tab("Browse"); await sleep(400);
      const r = await js(`(() => { document.getSelection().removeAllRanges(); document.execCommand("selectAll");
        const sel = document.getSelection().toString().trim(); document.getSelection().removeAllRanges();
        const us = (q) => { const e = document.querySelector(q); return e ? getComputedStyle(e).userSelect : null; };
        return { sel: sel.slice(0, 80), tab: us("button.tab"), chip: us(".topbar .mini"), search: us("input.search, .search input, input[type=search]") }; })()`);
      console.log(`        ${JSON.stringify(r)}`);
      if (r.sel) v.push(`Ctrl+A highlights app chrome: "${r.sel}"`);
      if (r.tab !== "none" || r.chip !== "none") v.push(`tabs / the top bar's chips selectable (tab ${r.tab}, chip ${r.chip})`);
      if (r.search && r.search === "none") v.push("the search field's text can't be selected");
      return v;
    });
    await reducedMotion(false); await setMotion(true);

    // ---- smooth wheel scrolling (hooks/useSmoothScroll.ts) on a library that scrolls ----
    // every cell's whole name: on a parallel stack ONLY.test answers by the name's hash (cell-filter.js), not by a prefix
    const SCROLL_CELLS = ["scroll:bound", "scroll:glide", "scroll:glide:browse", "scroll:glide:settings", "scroll:touchpad", "scroll:off", "scroll:off:reduced"];
    if (!ONLY || SCROLL_CELLS.some((n) => ONLY.test(n))) {
      await perfSetup();
      // the real boot: a fresh load lands on the Library, which renders its "empty" placeholder until the items arrive
      await win.loadURL(withToken(U + "/"));
      for (let i = 0; i < 100; i++) { if (await js(`document.querySelectorAll('.card.lib').length`) >= PERF_N) break; await sleep(100); }
      await js(PAGE); await sleep(1200);
    }
    await cell("scroll:bound", async () => {
      const d = dbg();
      const { result } = await d.sendCommand("Runtime.evaluate", { expression: `document.querySelector(".lib-scroll")` });
      if (!result.objectId) return ["no .lib-scroll after boot"];
      const { listeners } = await d.sendCommand("DOMDebugger.getEventListeners", { objectId: result.objectId });
      await d.sendCommand("Runtime.releaseObject", { objectId: result.objectId });
      const wheel = listeners.filter((l) => l.type === "wheel" && !l.passive);
      console.log(`        .lib-scroll after boot: ${wheel.length} non-passive wheel listener(s)`);
      return wheel.length ? [] : ["no wheel listener on .lib-scroll after booting into the Library — the smooth scroll never bound"];
    });
    const NOTCH = { deltaX: 0, deltaY: -120, wheelTicksX: 0, wheelTicksY: -1, hasPreciseScrollingDeltas: false };
    const notchRun = (sel) => wheelRun(sel, [NOTCH]);
    // Browse's grid needs a list to scroll: the matrix's web sources list nothing (an empty fixture), so the Browse cell lists
    // the stubbed paged Workshop source (BR_STUB, as tabs:browse does), its first page loaded, and puts the page back after
    const browseStub = async (fn, o = {}) => {
      makeBrowseThumbs();
      if (o.settings) await setSettings(o.settings);
      const ws = ((await http("GET", "/sources")).json ?? []).find((s) => s.supportsTagFilter && s.available);
      if (!ws) return ["no available Workshop source (supportsTagFilter) in /sources — proved nothing"];
      const ls0 = await js(`({ on: localStorage.getItem("liascape.browseOn"), only: localStorage.getItem("liascape.browseOnly"), bf: localStorage.getItem("liascape.browseFilter") })`);
      const d = dbg(); await d.sendCommand("Page.enable");
      const { identifier } = await d.sendCommand("Page.addScriptToEvaluateOnNewDocument", { source: BS.SHIM + BR_STUB(o) });
      // the React commit hook (perfSetup's, kept for the rest of the run once it ran), for a cell that counts renders
      const rc = o.rc ? (await d.sendCommand("Page.addScriptToEvaluateOnNewDocument", { source: RC_HOOK })).identifier : null;
      const boot = async () => { await win.loadURL(withToken(U + "/"));
        for (let i = 0; i < 100; i++) { if (await js(`document.querySelectorAll('.tab').length`) >= 3) break; await sleep(100); }
        await js(PAGE); };
      try {
        await boot(); await tab("Browse");
        await page(`await ${BS.only(JSON.stringify(ws.name))};`);
        for (let i = 0; i < 60 && !((await page(BR_AT))?.n >= BR_PER_PAGE); i++) await sleep(100);
        win.webContents.sendInputEvent({ type: "mouseMove", x: 2, y: 2 });
        return await fn();
      } finally {
        await d.sendCommand("Page.removeScriptToEvaluateOnNewDocument", { identifier });
        if (rc) await d.sendCommand("Page.removeScriptToEvaluateOnNewDocument", { identifier: rc });
        await js(`(() => { const r = (k, x) => x == null ? localStorage.removeItem(k) : localStorage.setItem(k, x);
          r("liascape.browseOn", ${JSON.stringify(ls0.on)}); r("liascape.browseOnly", ${JSON.stringify(ls0.only)}); r("liascape.browseFilter", ${JSON.stringify(ls0.bf)}); })()`);
        await boot(); await sleep(800);
      }
    };
    for (const [name, t, sel] of [["scroll:glide", "Library", ".lib-scroll"], ["scroll:glide:browse", "Browse", ".scroll:not(.lib-scroll):not(.settings)"], ["scroll:glide:settings", "Settings", ".scroll.settings"]]) {
      await cell(name, () => (t === "Browse" ? browseStub : (fn) => fn())(async () => {
        await tab(t);
        // Settings is a lazy chunk: its first visit mounts seconds later on the matrix's software GL
        for (let w = 0; w < 8000 && !(await js(`!!document.querySelector(${JSON.stringify(sel)})`)); w += 100) await sleep(100);
        await sleep(500);
        const r = await notchRun(sel);
        const v = [];
        if (r.room < 600) return [`${sel} can scroll only ${r.room} px — proved nothing`];
        if (!r.events.length) return ["no wheel event reached the page — proved nothing"];
        if (!r.events[0].dp) v.push("the notch was not cancelled (the browser scrolled it natively)");
        const ratio = r.travel / Math.abs(r.events[0].dy);
        if (ratio < 1.25 || ratio > 1.75) v.push(`travel ${r.travel.toFixed(0)} px = ${ratio.toFixed(2)}× the ${Math.abs(r.events[0].dy)} px step (1.25–1.75×)`);
        if (r.lastMove < 700) v.push(`scrollTop stopped ${r.lastMove.toFixed(0)} ms after the tick (a glide coasts ≥ 700 ms)`);
        if (r.moves < 15) v.push(`only ${r.moves} frames moved`);
        return v;
      }));
    }
    await cell("scroll:touchpad", async () => {
      await tab("Library"); await sleep(400);
      // a two-finger swipe: fractional precise deltas from rest, one landing on a whole 120 mid-gesture (a fast frame)
      const dys = [2.3, 5.1, 9.7, 13.4, 120, 12.2, 8.6, 4.1];
      const r = await wheelRun(".lib-scroll", dys.map((dy) => ({ deltaX: 0, deltaY: -dy, wheelTicksX: 0, wheelTicksY: -dy / 120, hasPreciseScrollingDeltas: true })));
      const v = [];
      const sum = dys.reduce((a, b) => a + b, 0);
      if (r.events.length !== dys.length) return [`${r.events.length} of ${dys.length} wheel events reached the page — proved nothing`];
      const cancelled = r.events.filter((e) => e.dp).map((e) => e.dy);
      if (cancelled.length) v.push(`touchpad events cancelled (glided): ${cancelled.join(", ")}`);
      if (Math.abs(r.travel - sum) > 3) v.push(`travel ${r.travel.toFixed(1)} px, the deltas sum to ${sum.toFixed(1)} (native)`);
      const settle = r.lastMove - r.lastEvent;
      if (settle > 4 * r.frame) v.push(`scrollTop still moved ${settle.toFixed(0)} ms after the last event (≤ 4 frames of ${r.frame.toFixed(1)} ms: no coast)`);
      return v;
    });
    const off = async (mode) => {
      if (mode === "off") await setMotion(false); else await reducedMotion(true);
      await tab("Library"); await sleep(400);
      const r = await notchRun(".lib-scroll");
      if (mode === "off") await setMotion(true); else await reducedMotion(false);
      const v = [];
      if (!r.events.length) return ["no wheel event reached the page — proved nothing"];
      if (r.events[0].dp) v.push("the notch was cancelled (the smooth scroll took it)");
      if (Math.abs(r.travel - Math.abs(r.events[0].dy)) > 2) v.push(`travel ${r.travel.toFixed(1)} px, native is the ${Math.abs(r.events[0].dy)} px step`);
      if (r.lastMove > 500) v.push(`scrollTop moved until ${r.lastMove.toFixed(0)} ms after the tick (native settles < 500 ms)`);
      return v;
    };
    await cell("scroll:off", () => off("off"));
    await cell("scroll:off:reduced", () => off("reduced"));
    await reducedMotion(false);

    // ---- perf: tab switches and the item sidebar on a full library ----
    if (!ONLY || ["perf:tabs", "tabs:keep", "perf:sidebar", "perf:sidebarKeep", "perf:listChange", "perf:plFold", "perf:dockRepaint"].some((c) => ONLY.test(c))) await perfSetup();
    // A tab switch: Browse → Library → Settings → Library → Browse, each one a real click (sendInputEvent) under a trace.
    // Per switch: the longest main-thread task, the layouts forced from script (a Layout inside a JS call: the effect that
    // reads a size before the frame would lay out anyway), and the React components that rendered / mounted.
    await cell("perf:tabs", async () => {
      const v = [];
      // the grid at its top, whatever a cell before it left: the playlist's cards (perfSetup) are there, so what a return
      // plays on a ticked card counts
      await tab("Library"); await js(`document.querySelector(".lib-scroll").scrollTop = 0`); await sleep(300);
      const ticks = await js(`(() => { const b = document.querySelector(".lib-scroll").getBoundingClientRect();
        return [...document.querySelectorAll(".lib-scroll .card.lib")].filter((c) => { const r = c.getBoundingClientRect(); return r.bottom > b.top && r.top < b.bottom && c.querySelector(".pl-toggle.on"); }).length; })()`);
      if (!ticks) v.push("no card of the playlist on screen — what a return plays on them proved nothing");
      await tab("Browse"); await sleep(800);
      const rows = [];
      for (const t of ["Library", "Settings", "Library", "Browse", "Library"]) {
        // measured and pointed at before the trace (the probe's own read forces a layout; a hand reaches the tab before it clicks)
        const at = await centreOf(".tab", t); win.webContents.sendInputEvent({ type: "mouseMove", x: at.x, y: at.y }); await sleep(400);
        const r = await perfStep(async () => { await clickAt(at); await sleep(900); });
        // the page the click asked for is the one showing (a kept page is in the document while hidden too)
        const showing = await js(`(() => { const sc = [...document.querySelectorAll(".app > .scroll")].filter((e) => e.offsetParent);
          return { n: sc.length, lib: sc.length === 1 && sc[0].classList.contains("lib-scroll") ? sc[0].querySelectorAll(".card.lib").length : -1,
            playing: document.querySelectorAll(".lib-scroll .card.playing").length, barPlaying: document.querySelectorAll(".pl-item.playing").length }; })()`);
        rows.push({ t, ...r, showing });
        console.log(`        → ${t.padEnd(8)} longest task ${r.longest.toFixed(0)} ms, busy ${r.busy.toFixed(0)} ms, script ${r.script.toFixed(0)} ms (one task ${r.maxScript.toFixed(0)} ms = ${(r.share * 100).toFixed(0)} %), ${r.forced} forced layouts (${r.forcedMs.toFixed(1)} ms), rendered ${r.rendered}, mounted ${r.mounted}, styled ${r.styled} of ${r.dom} elements in ${r.recalcs} recalcs (the largest ${r.styledMost}), ${r.rafs} rAF callbacks`);
      }
      const lib = rows.filter((r) => r.t === "Library");
      for (const r of rows) if (r.showing.n !== 1) v.push(`→ ${r.t}: ${r.showing.n} pages showing after the switch (one)`);
      for (const r of lib) if (r.showing.lib < PERF_N) v.push(`→ Library: the Library page isn't showing its ${PERF_N} cards (${r.showing.lib}) — nothing measured (proved nothing)`);
      // perfSetup's playing item is a Library card the playlist bar doesn't hold: the bar's travel to the playing item has
      // nothing to find (it must not look for it on every return)
      for (const r of lib) if (r.showing.playing !== 1 || r.showing.barPlaying) v.push(`→ Library: ${r.showing.playing} playing cards, ${r.showing.barPlaying} playing bar items (want 1, 0) — the rAF count proved nothing`);
      // the Library page stays mounted while another tab shows (App.tsx): coming back reveals it, nothing is built again
      for (const r of lib) if (r.mounted > PERF_KEPT_MOUNTS_MAX) v.push(`→ Library: ${r.mounted} components mounted (≤ ${PERF_KEPT_MOUNTS_MAX}): the page was built again, not kept`);
      // a page that is built (Settings, a first visit) builds in short slices: no one task runs most of the switch's script
      for (const r of rows) if (r.mounted >= PERF_BUILD_MOUNTS && r.share > PERF_SCRIPT_SHARE_MAX) v.push(`→ ${r.t}: one task ran ${(r.share * 100).toFixed(0)} % of the switch's script (${r.maxScript.toFixed(0)} of ${r.script.toFixed(0)} ms; ≤ ${PERF_SCRIPT_SHARE_MAX * 100} %)`);
      for (const r of rows) if (r.forced > PERF_FORCED_MAX) v.push(`→ ${r.t}: ${r.forced} layouts forced from script (≤ ${PERF_FORCED_MAX}): ${r.forcedBy}`);
      for (const r of lib) if (!r.styled) v.push("→ Library: the trace saw no style recalc — nothing measured (proved nothing)");
      for (const r of lib) if (r.styled > PERF_STYLED_MAX * r.dom) v.push(`→ Library: ${r.styled} elements restyled = ${(r.styled / r.dom).toFixed(2)}× the document's ${r.dom} (≤ ${PERF_STYLED_MAX}×): ${r.styledMost > r.styled / 2 ? "a whole-page restyle" : `an animation that runs on after the switch (${r.recalcs} recalcs, the largest ${r.styledMost})`}`);
      for (const r of lib) if (r.rafs > PERF_RAFS_MAX) v.push(`→ Library: ${r.rafs} requestAnimationFrame callbacks (≤ ${PERF_RAFS_MAX})`);
      return v;
    });
    // tabs:keep (on the PERF_N-card library) — the Library page is kept across tab switches (App.tsx <Activity>). Scrolled deep
    // with a card selected (a Ctrl+click) and its sidebar open (a right-click; nothing is applied), then Browse: the
    // Library's grid and sidebar are hidden, not gone, and take no room from Browse's grid; back on the Library: the same grid
    // element at the offset it was left at (the same card at the same place: the rows it skipped hold their size), nothing
    // selected, its sidebar showing and docked again.
    await cell("tabs:keep", async () => {
      const v = [];
      await tab("Library"); await sleep(500);
      const s0 = await page(`const sc = document.querySelector(".lib-scroll"); if (!sc) return null; sc.__kept = 1;
        const c = sc.querySelector(".card.lib .thumb-wrap"), cr = c.getBoundingClientRect();
        c.dispatchEvent(new MouseEvent("click", { bubbles: true, cancelable: true, ctrlKey: true }));
        c.dispatchEvent(new MouseEvent("contextmenu", { bubbles: true, cancelable: true, clientX: cr.x + 10, clientY: cr.y + 10 }));
        await m.sleep(500); sc.scrollTop = Math.round(0.6 * (sc.scrollHeight - sc.clientHeight)) + 37; await m.sleep(400);
        return { top: sc.scrollTop, sel: sc.querySelectorAll(".card.selected").length, side: !!document.querySelector('.side-panel[data-side="library"]:not(.closing)'), ...m.libAt() };`);
      if (!s0) return ["no Library grid"];
      if (!(s0.top > 1000) || !s0.sel || !s0.side) return [`couldn't set the Library up (scrolled ${s0.top} px, ${s0.sel} selected, sidebar ${s0.side}) — proved nothing`];
      await tab("Browse"); await sleep(300);
      // Browse's own filter column docks beside its grid with a margin of the same width: closed for this look, so any room left
      // is the Library's sidebar's
      const wf = (open) => page(`const t = document.querySelector('[data-wf-toggle][data-wf-page="browse"]'), c = () => document.querySelector('.wf-col[data-wf-page="browse"]');
        const was = !!c() && !c().classList.contains("closing"), w = c()?.getBoundingClientRect().width ?? 0, mr = parseFloat(getComputedStyle(document.querySelector(".br-scroll")).marginRight);
        if (was !== ${open}) t?.click(); for (let i = 0; i < 80 && (${open} ? !c() : !!c()); i++) await m.sleep(25); return { was, w, mr, open: !!c() };`);
      const f0 = await wf(false);
      console.log(`        Browse's own column ${f0.was ? `${f0.w.toFixed(1)} px wide, its grid's margin ${f0.mr.toFixed(1)} px` : "closed"}`);
      if (f0.open) v.push("on Browse: its filter column didn't close — the room beside the grid proves nothing");
      if (f0.was && Math.abs(f0.mr - f0.w) > 1) v.push(`on Browse: its grid leaves ${f0.mr} px beside its own ${f0.w} px column`);
      const b = await page(`const lib = document.querySelector(".lib-scroll"), sc = document.querySelector(".scroll");
        return { lib: !!lib, libShown: !!lib?.offsetParent, first: !!sc && !sc.classList.contains("lib-scroll") && !!sc.offsetParent,
          mr: sc ? parseFloat(getComputedStyle(sc).marginRight) : null, side: !!document.querySelector('.side-panel[data-side="library"]')?.offsetParent };`);
      if (!b.lib) v.push("on Browse: the Library's grid left the document (it is built again on the way back)");
      if (b.libShown) v.push("on Browse: the Library's grid still shows");
      if (!b.first) v.push("on Browse: the document's first .scroll isn't Browse's showing grid");
      if (b.mr) v.push(`on Browse: its grid leaves ${b.mr} px on its right for the Library's hidden sidebar`);
      if (b.side) v.push("on Browse: the Library's sidebar still shows");
      if (f0.was) await wf(true);
      await tab("Library"); await sleep(300);
      const l = await page(`const sc = document.querySelector(".lib-scroll"); return { same: sc?.__kept === 1, top: sc?.scrollTop, sel: sc?.querySelectorAll(".card.selected").length,
        side: !!document.querySelector('.side-panel[data-side="library"]:not(.closing)')?.offsetParent, mr: sc ? parseFloat(getComputedStyle(sc).marginRight) : 0, ...m.libAt() };`);
      console.log(`        left at ${s0.top.toFixed(1)} px ("${s0.id}" at ${s0.y?.toFixed(1)} px); back at ${l.top?.toFixed(1)} px ("${l.id}" at ${l.y?.toFixed(1)} px)`);
      if (!l.same) v.push("back on the Library: its grid is a new element (built again, not kept)");
      if (Math.abs(l.top - s0.top) > BR_TOL || l.id !== s0.id || Math.abs(l.y - s0.y) > BR_TOL)
        v.push(`back on the Library: the grid is at ${l.top} px ("${l.id}" at ${l.y?.toFixed(1)} px), not where it was left (${s0.top} px, "${s0.id}" at ${s0.y?.toFixed(1)} px)`);
      if (l.sel) v.push(`back on the Library: ${l.sel} cards still selected`);
      if (!l.side) v.push("back on the Library: the focused card's sidebar isn't showing");
      else if (!(l.mr > 0)) v.push("back on the Library: its sidebar shows but the grid doesn't make room for it (not docked)");
      win.webContents.sendInputEvent({ type: "keyDown", keyCode: "Escape" }); win.webContents.sendInputEvent({ type: "keyUp", keyCode: "Escape" }); await sleep(500);
      return v;
    });
    // The item sidebar: right-click a card (opens it), two more cards (switches), Escape (closes). A focus change re-renders
    // the sidebar, not the grid: every card and the playlist bar keep their props, so their memo holds.
    await cell("perf:sidebar", async () => {
      const v = [];
      await tab("Library"); await sleep(800);
      // the n-th card on screen that isn't the focused one (the docked sidebar re-fits the grid: positions move), measured
      // before the step's trace — the probe's own read would force a layout
      const cardAt = (n) => page(`const f = document.querySelector(".card.focused .thumb-wrap");
        const on = [...document.querySelectorAll(".card.lib .thumb-wrap")].filter((e) => e !== f).map((e) => e.getBoundingClientRect())
          .filter((b) => b.width > 0 && b.top > 0 && b.bottom < innerHeight - 200 && b.right < (document.querySelector(".side-panel")?.getBoundingClientRect().left ?? innerWidth));
        const b = on[${n}]; return b ? { x: Math.round(b.x + b.width / 2), y: Math.round(b.y + b.height / 3) } : null;`);
      let prevSide = null;
      for (const [what, n] of [["open", 0], ["switch", 1], ["switch", 2], ["close", null]]) {
        const at = n == null ? null : await cardAt(n);
        if (n != null && !at) { v.push(`${what}: no card on screen to right-click`); break; }
        if (at) win.webContents.sendInputEvent({ type: "mouseMove", x: at.x, y: at.y }); // the pointer gets there first
        await sleep(400);
        const r = await perfStep(async () => {
          if (at) await clickAt(at, "right");
          else { win.webContents.sendInputEvent({ type: "keyDown", keyCode: "Escape" }); await sleep(80); win.webContents.sendInputEvent({ type: "keyUp", keyCode: "Escape" }); }
          await sleep(700);
        }, { gridScroll: true });
        const side = await js(`document.querySelector(".side-panel:not(.closing)")?.dataset.sideId ?? null`);
        console.log(`        ${what.padEnd(6)} longest task ${r.longest.toFixed(0)} ms, busy ${r.busy.toFixed(0)} ms, script ${r.script.toFixed(0)} ms (one task ${r.maxScript.toFixed(0)} ms), ${r.forced} forced layouts (${r.forcedMs.toFixed(1)} ms; ${r.scrollForced} more in the grid's own scroll step), rendered ${r.rendered}, mounted ${r.mounted}`);
        if (what === "close" ? side : !side || side === prevSide) { v.push(`${what}: the sidebar is ${side ? (side === prevSide ? "still on the same item" : "still open") : "not open"} — nothing measured (proved nothing)`); break; }
        prevSide = side;
        if (r.rendered > PERF_SIDE_RENDERS_MAX) v.push(`${what}: ${r.rendered} components re-rendered (≤ ${PERF_SIDE_RENDERS_MAX}: the grid's cards and the playlist bar must not) — most: ${r.who}`);
        if (r.forced > PERF_FORCED_MAX) v.push(`${what}: ${r.forced} layouts forced from script (≤ ${PERF_FORCED_MAX}): ${r.forcedBy}`);
      }
      win.webContents.sendInputEvent({ type: "mouseMove", x: 2, y: 2 });
      return v;
    });
    // The opening holds the clicked card's row for KEEP_MS (hooks/gridKeys.ts keepCardInView), then shows the card whole. That
    // timer is the one of 200 ms set while the right-click is handled: the page's layout is made dirty right before it runs,
    // every time, so a read of a place in it forces a layout. The card is one the view's bottom cuts, so the look must scroll.
    await cell("perf:sidebarKeep", async () => {
      const v = [], KEEP_MS = 200;
      await tab("Library"); await sleep(500);
      await js(`(() => { if (window.__keep) return; const K = window.__keep = { what: null, n: 0, arming: false, roots: new Set() };
        const d = document.createElement("div"); d.style.cssText = "position:absolute;left:0;top:0;width:1px;height:1px;visibility:hidden"; document.body.append(d);
        const sc = () => document.querySelector(".lib-scroll"), st = window.setTimeout.bind(window), P = ResizeObserver.prototype, { observe, disconnect } = P;
        P.observe = function (e, ...a) { if (e === document.documentElement) K.roots.add(this); return observe.call(this, e, ...a); };
        P.disconnect = function () { K.roots.delete(this); return disconnect.call(this); };
        addEventListener("contextmenu", () => { K.arming = true; }, true); addEventListener("contextmenu", () => { K.arming = false; });
        sc().addEventListener("scroll", () => { if (K.at && K.moved == null) K.moved = performance.now() - K.at; });
        window.setTimeout = (f, ms, ...a) => st(!(K.what && K.arming && ms === ${KEEP_MS}) ? f : () => {
          const s = sc(); K.n++; K.cols = s.style.getPropertyValue("--cols"); K.at = performance.now(); K.moved = null;
          d.style.width = (K.w = (K.w ?? 1) % 2 + 1) + "px";
          if (K.what === "refit") s.style.marginLeft = "220px"; // as a docked filter column takes it
          f(...a);
          if (K.what === "wheel") s.dispatchEvent(new WheelEvent("wheel", { deltaY: 0 }));
          if (K.what === "hidden") { s.style.display = "none"; st(() => { s.style.display = ""; }, 300); }
        }, ms, ...a); })()`);
      const esc = async () => { win.webContents.sendInputEvent({ type: "keyDown", keyCode: "Escape" }); win.webContents.sendInputEvent({ type: "keyUp", keyCode: "Escape" }); await sleep(900); };
      for (const [what, motion] of [["dirty", true], ["refit", true], ["wheel", true], ["hidden", true], ["dirty", false]]) {
        const name = motion ? what : `${what}, motion off`;
        await setMotion(motion); await tab("Library"); await sleep(500);
        // the first card that starts below the list's first view, scrolled until the view's bottom cuts its last 40 px or so
        const at = await page(`const sc = document.querySelector(".lib-scroll"), past = (x) => x.getBoundingClientRect().bottom - sc.getBoundingClientRect().top - sc.clientTop - sc.clientHeight;
          sc.scrollTop = 0; const c = [...sc.querySelectorAll(".card.lib")].find((x) => past(x) > x.offsetHeight), low = () => past(c);
          sc.scrollTop = low() - 40; await m.sleep(400);
          const b = c.querySelector(".thumb-wrap").getBoundingClientRect(); return { key: c.dataset.key, cut: low(), x: Math.round(b.x + b.width / 2), y: Math.round(b.y + 20) };`);
        if (!(at.cut > 20 && at.cut < 60)) { v.push(`${name}: the view cuts ${at.cut.toFixed(1)} px of the card, not about 40 — proved nothing`); continue; }
        win.webContents.sendInputEvent({ type: "mouseMove", x: at.x, y: at.y }); await sleep(400);
        await js(`Object.assign(window.__keep, { what: ${JSON.stringify(what)}, n: 0, at: 0 })`);
        const r = await perfStep(async () => { await clickAt(at, "right"); await sleep(900); }, { gridScroll: true });
        const s = await page(`const sc = document.querySelector(".lib-scroll"), k = window.__keep, c = document.querySelector(".card.lib.focused"); k.what = null;
          const b = c?.getBoundingClientRect(), t = sc.getBoundingClientRect().top + sc.clientTop;
          const out = { n: k.n, key: c?.dataset.key, over: b && t - b.top, under: b && b.bottom - t - sc.clientHeight, moved: k.moved, cols0: k.cols, cols: sc.style.getPropertyValue("--cols"), roots: k.roots.size };
          sc.style.marginLeft = ""; return out;`);
        console.log(`        ${name}: ${r.forced} forced layouts (${r.scrollForced} more in the grid's own scroll step), the card ${s.over > 0.5 ? s.over.toFixed(1) + " px over the top" : s.under > 0.5 ? s.under.toFixed(1) + " px under the bottom" : "whole in view"}, scrolled ${s.moved == null ? "never" : s.moved.toFixed(0) + " ms"} after the timer, columns ${s.cols0} → ${s.cols}`);
        if (s.n !== 1 || s.key !== at.key) v.push(`${name}: ${s.n} timers of ${KEEP_MS} ms set by the right-click (want the keep's one), the sidebar on ${s.key === at.key ? "the card" : "another card"} — proved nothing`);
        if (r.forced > PERF_FORCED_MAX) v.push(`${name}: ${r.forced} layouts forced from script (≤ ${PERF_FORCED_MAX}): ${r.forcedBy}`);
        if (what === "refit" && s.cols === s.cols0) v.push(`refit: the grid kept its ${s.cols} columns — proved nothing`);
        if (["dirty", "refit"].includes(what) && (s.over > 0.5 || s.under > 0.5)) v.push(`${name}: the card isn't whole in view (${s.over.toFixed(1)} px over the top, ${s.under.toFixed(1)} px under the bottom)`);
        if (what === "wheel" && (s.moved != null || !(s.under > 0.5))) v.push(s.moved != null ? `wheel: the list scrolled ${s.moved.toFixed(0)} ms after the user's wheel took it over` : "wheel: the card was whole already — proved nothing");
        if (s.roots) v.push(`${name}: ${s.roots} observers of the page left behind`);
        await esc();
      }
      await setMotion(true);
      win.webContents.sendInputEvent({ type: "mouseMove", x: 2, y: 2 });
      return v;
    });
    // A list change on the PERF_N-card Library with motion on: a search that drops most cards (those on screen leave, a kept one
    // glides in), its clearing (they join again), and a clearing while the cards still leave (they turn back). usePresence's
    // commit reads every card's box and every turning card's style in one batch before it starts or stops any animation: a read
    // after each card's el.animate forced a style recalc and a layout per animated card (35 in one task on Browse's search,
    // 20-30 ms of a 45 ms task), one after each turning card's cancel a page-wide restyle per card. Allowed per change: the
    // render's read of the old list and the commit's of the new one.
    await cell("perf:listChange", async () => {
      const v = [];
      await setMotion(true);
      await tab("Library"); await sleep(600);
      await js(`document.querySelector(".lib-scroll").scrollTop = 0`); await sleep(400);
      const search = (q) => page(`const i = [...document.querySelectorAll(".tsearch input.search")].find((x) => x.checkVisibility()); if (!i) return false;
        Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value").set.call(i, ${JSON.stringify(q)}); i.dispatchEvent(new Event("input", { bubbles: true })); return true;`);
      // the cards the list's change animates: every Element.animate of the step (opacity / translate / scale) counted in the page
      await js(`(() => { if (window.__anN != null) return; window.__anN = 0; const a = Element.prototype.animate;
        Element.prototype.animate = function (...x) { if (this.closest?.(".lib-scroll")) window.__anN++; return a.apply(this, x); }; })()`);
      // "back": the search cleared while its leaving cards are still on their way out (220 ms): they turn round from where
      // they are, each one's opacity and scale read
      for (const [what, qs] of [["narrow", ["perf 1"]], ["clear", [""]], ["back", ["perf 1", ""]]]) {
        await js(`window.__anN = 0`);
        let typed = false;
        const r = await perfStep(async () => { for (const q of qs) { typed = await search(q); await sleep(80); } await sleep(1200); });
        const n = await js(`window.__anN`), max = PERF_LIST_FORCED_MAX * qs.length, smax = PERF_LIST_STYLE_MAX * qs.length;
        console.log(`        ${what.padEnd(6)} longest task ${r.longest.toFixed(0)} ms, ${n} cards animated, ${r.forced} forced layouts (${r.forcedMs.toFixed(1)} ms), ${r.forcedStyle} forced style recalcs: ${r.forcedBy.split(", ").slice(0, 8).join(", ")}`);
        if (!typed) return ["no search field"];
        if (n < 10) { v.push(`${what}: only ${n} cards animated (want ≥ 10) — proved nothing`); continue; }
        if (r.forced > max) v.push(`${what}: ${r.forced} layouts forced from script for ${n} animated cards (≤ ${max}): a box read between the animations' starts`);
        if (r.forcedStyle > smax) v.push(`${what}: ${r.forcedStyle} style recalcs forced from script for ${n} animated cards (≤ ${smax}): a computed style read between the animations' starts or stops`);
      }
      await search(""); await sleep(600);
      return v;
    });
    // The playlist bar's fold on a long playlist (every library item, PERF_N): each click a real one under a trace. The items
    // stay mounted while the bar is folded (hidden, not unmounted), so neither click builds or tears down a component per
    // item; prints the click's longest task.
    await cell("perf:plFold", async () => {
      const v = [];
      const lib = (await http("GET", "/library")).json ?? [];
      const all = lib.map((i) => i.videoPath);
      if (all.length < PERF_N) return [`only ${all.length} library items — proved nothing`];
      await post("/playlist/state", { videoPaths: all, settings: null, name: null });
      await setSettings({ isPlaylistBarCollapsed: false });
      await win.loadURL(withToken(U + "/")); // the open page doesn't see a /settings POST
      for (let i = 0; i < 100; i++) { if (await js(`document.querySelectorAll('.pl-item').length`) >= all.length) break; await sleep(100); }
      await js(PAGE); await tab("Library"); await sleep(1200);
      const n0 = await js(`document.querySelectorAll(".pl-item").length`);
      if (n0 < all.length) return [`${n0} of ${all.length} playlist items rendered — proved nothing`];
      // the row's scroll offset comes back with it (kept, not built again)
      const left0 = await page(`const r = document.querySelector(".playlist-bar-row"); r.scrollLeft = 1000; await m.sleep(300); return r.scrollLeft;`);
      if (!(left0 > 500)) return [`the row scrolled to ${left0} px, not 1000 — proved nothing`];
      for (const dir of ["collapse", "expand"]) {
        // the chevron, pointed at before the trace: the fold moves the bar's head
        const at = await page(`const b = document.querySelector(".pl-fold").getBoundingClientRect(); return { x: Math.round(b.x + b.width / 2), y: Math.round(b.y + b.height / 2) };`);
        win.webContents.sendInputEvent({ type: "mouseMove", x: at.x, y: at.y }); await sleep(400);
        // the hand leaves once it has clicked: an expanding row rising under a still pointer would hover an item, and the
        // hover's own first glow placement (PlItem, probe-plbar bar:sweepCost) isn't the fold's cost
        const r = await perfStep(async () => { await clickAt(at); win.webContents.sendInputEvent({ type: "mouseMove", x: 2, y: 2 }); await sleep(1000); });
        const s1 = await js(`({ exp: document.querySelector(".pl-fold").getAttribute("aria-expanded"), items: document.querySelectorAll(".pl-item").length })`);
        console.log(`        ${dir.padEnd(8)} longest task ${r.longest.toFixed(0)} ms, busy ${r.busy.toFixed(0)} ms, script ${r.script.toFixed(0)} ms, ${r.forced} forced layouts (${r.forcedMs.toFixed(1)} ms),`
          + ` rendered ${r.rendered}, mounted ${r.mounted}, unmounted ${r.unmounted}; ${s1.items} items in the document — most: ${r.who}`);
        if (s1.exp !== String(dir === "expand")) { v.push(`${dir}: aria-expanded is ${s1.exp} after the click — nothing measured (proved nothing)`); break; }
        if (r.mounted > PERF_FOLD_MAX) v.push(`${dir}: ${r.mounted} components mounted (≤ ${PERF_FOLD_MAX}): the items were built again`);
        if (r.unmounted > PERF_FOLD_MAX) v.push(`${dir}: ${r.unmounted} components unmounted (≤ ${PERF_FOLD_MAX}): the items were torn down`);
        if (r.rendered > PERF_FOLD_MAX) v.push(`${dir}: ${r.rendered} components re-rendered (≤ ${PERF_FOLD_MAX}) — most: ${r.who}`);
        if (r.forced > PERF_FORCED_MAX) v.push(`${dir}: ${r.forced} layouts forced from script (≤ ${PERF_FORCED_MAX}): ${r.forcedBy}`);
      }
      const left1 = await js(`document.querySelector(".playlist-bar-row")?.scrollLeft ?? null`);
      console.log(`        the row's scroll offset: ${left0} px before the fold, ${left1} after it`);
      if (!v.length && Math.abs(left1 - left0) > 1) v.push(`the row came back at scroll offset ${left1} px, not the ${left0} px it was left at`);
      // perfSetup's playlist again: the Library's own first items would tick every card on screen for the cells after this one
      await post("/playlist/state", { videoPaths: perfPaths.slice(0, PERF_PLAYLIST), settings: null, name: null });
      win.webContents.sendInputEvent({ type: "mouseMove", x: 2, y: 2 });
      return v;
    });
    // The dock on a heavy Library (a long playlist, autoplaying video thumbnails, the live wallpaper behind the tab, a playing
    // card): a dock frame doesn't repaint the whole playlist bar (every z-index write does — the dock writes an item's stacking
    // RANK, which changes only when the items' order does), and that rank stacks the items exactly as their magnification
    // does (the more magnified on top, equal ones in DOM order, barely moved ones under the bar's head). Prints the layer
    // tree (element + Chromium's compositing reasons) and what repainted most.
    await cell("perf:dockRepaint", async () => {
      const v = [];
      const lib = (await http("GET", "/library")).json ?? [];
      const vids = lib.filter((i) => !i.isScene).map((i) => i.videoPath);
      if (vids.length < DOCK_PLAYLIST) return [`only ${vids.length} library videos — the cell proves nothing`];
      await post("/playlist/state", { videoPaths: vids.slice(0, DOCK_PLAYLIST), settings: null, name: null });
      await setSettings({ previewNotHovered: ["gif", "video", "image"], liveWallpaperBehindAllTabs: true, isPlaylistBarCollapsed: false });
      await post("/apply", { path: vids[2] });
      for (let i = 0; i < 60 && (await http("GET", "/current")).json?.path !== vids[2]; i++) await sleep(250);
      await win.loadURL(withToken(U + "/")); // the open page doesn't see a /settings POST
      for (let i = 0; i < 100; i++) { if (await js(`document.querySelectorAll('.pl-item').length`) >= DOCK_PLAYLIST) break; await sleep(100); }
      await js(PAGE); await tab("Library");
      win.webContents.sendInputEvent({ type: "mouseMove", x: 2, y: 300 });
      const ready = async () => js(`({ vids: [...document.querySelectorAll(".card video.thumb.anim")].filter((x) => x.readyState >= 2).length,
        bg: !!document.querySelector("video.settings-bg"), playing: !!document.querySelector(".card.playing") })`);
      let st;
      for (let i = 0; i < 60; i++) { st = await ready(); if (st.vids >= 2 && st.bg && st.playing) break; await sleep(250); }
      if (st.vids < 2 || !st.bg || !st.playing) return [`no heavy Library to measure (${st.vids} autoplaying card videos, live wallpaper ${st.bg}, playing card ${st.playing}) — proved nothing`];
      await sleep(800);
      const d = dbg();
      await d.sendCommand("DOM.enable"); await d.sendCommand("DOM.getDocument", { depth: 0 });
      const label = async (backendNodeId) => {
        const n = await d.sendCommand("DOM.describeNode", { backendNodeId }).then((x) => x.node).catch(() => null);
        const cls = (n?.attributes ?? []).reduce((a, x, i, arr) => (x === "class" ? arr[i + 1] : a), "");
        return n ? `${n.localName}${cls ? "." + cls.split(" ").join(".") : ""}` : "?";
      };
      // the layer tree of the next commit, by element + reasons
      let tree = null;
      const onTree = (_e, m, p) => { if (m === "LayerTree.layerTreeDidChange" && p.layers) tree = p.layers; };
      d.on("message", onTree);
      await d.sendCommand("LayerTree.enable");
      for (let i = 0; i < 40 && !tree; i++) { if (i % 10 === 9) win.webContents.invalidate(); await sleep(100); }
      d.removeListener("message", onTree);
      const by = new Map();
      for (const l of tree ?? []) {
        const why = (await d.sendCommand("LayerTree.compositingReasons", { layerId: l.layerId }).catch(() => ({}))).compositingReasonIds ?? [];
        const k = `${l.backendNodeId ? (await label(l.backendNodeId)).split(".").slice(0, 2).join(".") : "(no element)"} [${why.join(",")}]`;
        by.set(k, (by.get(k) ?? 0) + 1);
      }
      await d.sendCommand("LayerTree.disable");
      console.log(`        idle: ${tree?.length ?? 0} layers — ${[...by.entries()].sort((a, b) => b[1] - a[1]).map(([k, c]) => `${c}× ${k}`).join(", ")}`);
      // per dock frame (its "dockframe" signal comes after its writes): the order the z-indexes give vs the magnification's
      await js(`(() => { const row = document.querySelector(".playlist-bar-row"); window.__dz = { bad: [], moved: 0 };
        const mag = ${DOCK_GROW} / row.children[0].offsetHeight; // read once: a read in the listener would force the frame's layout
        row.addEventListener("dockframe", () => {
          const its = [...row.children].map((e, i) => { const t = e.style.getPropertyValue("--dock"); if (!t) return null;
            // the amount ×100 (the dock's stacking key before rounding), from the written scale (4 decimals: ±0.07)
            const sc = +/scale\\(([-\\d.]+)\\)/.exec(t)[1], k = Math.max(0, (sc - 1) / mag) * 100;
            return { i, k, z: +e.style.zIndex }; }).filter(Boolean);
          window.__dz.moved = Math.max(window.__dz.moved, its.length);
          const bad = (x) => { if (window.__dz.bad.length < 5) window.__dz.bad.push(x); };
          for (const p of its) {
            if ((p.k >= 1 && p.z < 2) || (p.k < 0.4 && p.z >= 2)) bad("item " + p.i + " (amount " + p.k.toFixed(2) + "%) z " + p.z + " vs the head's 2");
            for (const q of its) if (p.i !== q.i && p.k - q.k > 1.5 && p.z <= q.z)
              bad("item " + p.i + " (" + p.k.toFixed(1) + "%) under item " + q.i + " (" + q.k.toFixed(1) + "%): z " + p.z + " / " + q.z);
          }
        }); })()`);
      // a sweep across the bar's items under a trace, ending at rest on one
      const r = await page(`const its = [...document.querySelectorAll(".pl-item")].map((e) => e.getBoundingClientRect()).filter((b) => b.right < innerWidth);
        return its.length < 4 ? null : { y: its[0].y + its[0].height / 2, x0: its[0].x + 4, x1: its[its.length - 1].right - 4 };`);
      if (!r) return ["fewer than 4 playlist bar items on screen — proved nothing"];
      const bar = (await d.sendCommand("DOM.describeNode", { objectId: (await d.sendCommand("Runtime.evaluate", { expression: `document.querySelector(".playlist-bar")` })).result.objectId })).node.backendNodeId;
      const evs = []; let done;
      const onMsg = (_e, m, p) => { if (m === "Tracing.dataCollected") evs.push(...p.value); else if (m === "Tracing.tracingComplete") done(); };
      d.on("message", onMsg);
      await d.sendCommand("Tracing.start", { traceConfig: { includedCategories: ["devtools.timeline"] }, transferMode: "ReportEvents" });
      for (let i = 0; i <= 120; i++) { win.webContents.sendInputEvent({ type: "mouseMove", x: Math.round(r.x0 + (r.x1 - r.x0) * (i / 120)), y: Math.round(r.y) }); await sleep(16); }
      const mid = Math.round((r.x0 + r.x1) / 2);
      for (let i = 0; i <= 30; i++) { win.webContents.sendInputEvent({ type: "mouseMove", x: Math.round(r.x1 + (mid - r.x1) * (i / 30)), y: Math.round(r.y) }); await sleep(16); }
      await sleep(500);
      const complete = new Promise((res) => { done = res; });
      await d.sendCommand("Tracing.end"); await complete; d.removeListener("message", onMsg);
      const frames = evs.filter((e) => e.name === "EventDispatch" && e.args?.data?.type === "dockframe").length;
      const barPaints = evs.filter((e) => e.name === "Paint" && e.args?.data?.nodeId === bar).length;
      const painted = new Map(); for (const e of evs) if (e.name === "Paint" && e.args?.data?.nodeId) painted.set(e.args.data.nodeId, (painted.get(e.args.data.nodeId) ?? 0) + 1);
      const most = [];
      for (const [id, c] of [...painted.entries()].sort((a, b) => b[1] - a[1]).slice(0, 5)) most.push(`${c}× ${await label(id)}`);
      const dz = await js(`window.__dz`);
      console.log(`        sweep: ${frames} dock frames, the bar repainted ${barPaints}× (${frames ? (barPaints / frames).toFixed(2) : "-"} per frame), up to ${dz.moved} items moved at once; most repainted: ${most.join(", ")}`);
      if (frames < 40) v.push(`only ${frames} dock frames during the sweep — proved nothing`);
      if (dz.moved < 3) v.push(`at most ${dz.moved} items moved at once — the stacking proved nothing`);
      for (const x of dz.bad) v.push(`stacking differs from the magnification: ${x}`);
      if (frames && barPaints / frames > DOCK_BAR_REPAINTS_MAX) v.push(`the playlist bar repainted in ${barPaints} of ${frames} dock frames (≤ ${DOCK_BAR_REPAINTS_MAX} per frame: every z-index write repaints it)`);
      win.webContents.sendInputEvent({ type: "mouseMove", x: 2, y: 2 });
      return v;
    });

    // The playlist bar on a long playlist: an item more than a view away from the row's view is skipped for good (computed
    // content-visibility: hidden, hooks/useFarItems.ts), so Chromium doesn't ask where it is in every frame of the Library's
    // scroll (each `auto` item is asked three times a frame: half of that work with ~320 items).
    // (the item being dragged is on screen at opacity 0: its copy under the pointer shows)
    const FAR = `(() => { const row = document.querySelector(".playlist-bar-row"), b = row.getBoundingClientRect(), its = [...row.children], box = its.map((e) => e.getBoundingClientRect());
      const cv = its.map((e) => getComputedStyle(e).contentVisibility), on = its.map((e, i) => box[i].right > b.left && box[i].left < b.right);
      const pitch = box[1].left - box[0].left; return { n: its.length, asked: cv.filter((c) => c !== "hidden").length, may: Math.ceil(3 * b.width / pitch) + 3, on: on.filter(Boolean).length,
        empty: its.filter((e, i) => on[i] && cv[i] === "hidden" && getComputedStyle(e).opacity !== "0").length, onVideo: its.filter((e, i) => on[i] && e.querySelector("video")).length,
        offVideo: its.filter((e, i) => !on[i] && e.querySelector("video")).length, x: Math.round(row.scrollLeft), room: row.scrollWidth - row.clientWidth }; })()`;
    const longBar = async () => {
      await perfSetup();
      await post("/playlist/state", { videoPaths: perfPaths, settings: null, name: null });
      await post("/apply", { path: perfPaths[PERF_N - 10] });
      await setSettings({ previewNotHovered: ["gif", "video", "image"], isPlaylistBarCollapsed: false, liveWallpaperBehindAllTabs: false });
      await win.loadURL(withToken(U + "/"));
      for (let i = 0; i < 100; i++) { if (await js(`document.querySelectorAll('.pl-item').length`) >= PERF_N) break; await sleep(100); }
      await js(PAGE); await resize(1400, 900); await tab("Library"); await sleep(1500);
    };
    const shortBar = async () => { win.webContents.sendInputEvent({ type: "mouseMove", x: 2, y: 2 }); await post("/playlist/state", { videoPaths: perfPaths.slice(0, PERF_PLAYLIST), settings: null, name: null }); await post("/apply", { path: perfPaths[PERF_N - 1] }); };
    const toLeft = (x) => js(`document.querySelector(".playlist-bar-row").scrollLeft = ${x}`);
    await cell("perf:barFar", async () => {
      const v = [];
      await longBar();
      for (const [where, x] of [["its start", 0], ["its middle", 9000], ["its end", 1e6]]) {
        await toLeft(x);
        let r; for (let i = 0; i < 60; i++) { r = await js(FAR); if (i > 3 && r.onVideo >= r.on - 2 && !r.offVideo) break; await sleep(100); }
        console.log(`        at ${where}: ${JSON.stringify(r)}`);
        if (r.n < PERF_N || r.room < 3 * 1400) return [`${r.n} items, ${r.room} px of room: no long playlist — proved nothing`];
        if (r.asked > r.may) v.push(`at ${where} ${r.asked} of the ${r.n} items are still asked where they are in every frame (≤ ${r.may}: a view each side)`);
        if (r.empty) v.push(`at ${where} ${r.empty} items on screen are skipped (empty)`);
        if (r.onVideo < r.on - 2) v.push(`at ${where} only ${r.onVideo} of the ${r.on} items on screen play their preview`);
        if (r.offVideo) v.push(`at ${where} ${r.offVideo} items off screen keep their preview playing`);
      }
      // Tab reaches every item's own button: none is skipped for good while the keyboard tabs; a press ends that
      win.webContents.sendInputEvent({ type: "keyDown", keyCode: "Tab" }); win.webContents.sendInputEvent({ type: "keyUp", keyCode: "Tab" }); await sleep(200);
      const k = await js(FAR); if (k.asked !== k.n) v.push(`while the keyboard tabs ${k.n - k.asked} items' buttons can't take the focus`);
      win.webContents.sendInputEvent({ type: "mouseDown", x: 700, y: 3, button: "left", clickCount: 1 }); win.webContents.sendInputEvent({ type: "mouseUp", x: 700, y: 3, button: "left", clickCount: 1 }); await sleep(200);
      const p = await js(FAR); if (p.asked > p.may) v.push(`after a press ended the tabbing ${p.asked} items are still asked (≤ ${p.may})`);
      await shortBar();
      return v;
    });
    // …and none it brings on screen is empty, not for a frame: the glide to the playing item (its first steps are longer than a
    // view), and an item dragged past the row's edge to a place that was off screen
    await cell("perf:barFarGlide", async () => {
      const v = [];
      await longBar();
      // sampled after the glide's own write in each frame (started after it, so its callback runs after it)
      const WATCH = `(() => { const w = window.__fw = { n: 0, step: 0, empty: 0, frames: 0 }; let last = null; const row = document.querySelector(".playlist-bar-row");
        const tick = () => { if (window.__fw !== w) return; const r = ${FAR}; w.n++; if (last !== null && r.x !== last) { w.frames++; w.step = Math.max(w.step, Math.abs(r.x - last)); } last = r.x; if (r.empty) { w.empty++; w.most = Math.max(w.most ?? 0, r.empty); } requestAnimationFrame(tick); };
        last = Math.round(row.scrollLeft); requestAnimationFrame(tick); })()`;
      await toLeft(0); await sleep(500);
      await js(`document.querySelector(".playlist-bar-head .go-playing").click(); ${WATCH}`);
      await sleep(2500);
      const g = await js(`(() => { const w = window.__fw; window.__fw = null; return { ...w, seen: (() => { const b = document.querySelector(".pl-item.playing")?.getBoundingClientRect(); return !!b && b.left >= 0 && b.right <= innerWidth; })() }; })()`);
      console.log(`        the glide: ${JSON.stringify(g)}`);
      if (!g.seen || g.step < 1400) v.push(`the glide's longest step was ${g.step} px, the playing item ${g.seen ? "" : "not "}on screen — proved nothing`);
      if (g.empty) v.push(`${g.empty} frames of the glide showed empty items (up to ${g.most})`);
      win.webContents.sendInputEvent({ type: "keyDown", keyCode: "Escape" }); win.webContents.sendInputEvent({ type: "keyUp", keyCode: "Escape" });
      await toLeft(0); await sleep(1500);
      const at = await js(`(() => { const row = document.querySelector(".playlist-bar-row"), b = row.children[1].getBoundingClientRect(), r = row.getBoundingClientRect(); return { key: row.children[1].dataset.key, x: Math.round(b.x + b.width / 2), y: Math.round(b.y + b.height / 2), right: Math.round(r.right), on: Math.floor(r.width / b.width) }; })()`);
      const mouse = (type, x) => win.webContents.sendInputEvent({ type, x, y: at.y, button: "left", clickCount: 1, ...(type === "mouseMove" ? { modifiers: ["leftButtonDown"] } : {}) });
      win.webContents.sendInputEvent({ type: "mouseMove", x: at.x, y: at.y }); await sleep(100);
      mouse("mouseDown", at.x); await js(WATCH);
      for (let i = 1; i <= 30; i++) { mouse("mouseMove", Math.round(at.x + (at.right - 30 - at.x) * i / 30)); await sleep(16); }
      for (let i = 0; i < 100 && (await js(`document.querySelector(".playlist-bar-row").scrollLeft`)) < 3500; i++) await sleep(50);
      mouse("mouseMove", 700); await sleep(500);
      await shot("barFar-drag");
      mouse("mouseUp", 700); await sleep(900);
      const w = await js(`(() => { const w = window.__fw; window.__fw = null; const e = document.querySelector('.pl-item[data-key=' + JSON.stringify(${JSON.stringify(at.key)}) + ']'), b = e.getBoundingClientRect(); return { ...w, to: [...e.parentElement.children].indexOf(e), seen: b.right > 0 && b.left < innerWidth, now: ${FAR} }; })()`);
      await shot("barFar-dropped");
      const saved = ((await http("GET", "/playlist/state")).json?.videoPaths ?? []).indexOf(at.key);
      console.log(`        the drag: ${JSON.stringify(w)}, saved at ${saved}`);
      if (w.to <= at.on * 2) v.push(`the dragged item landed at ${w.to} (over ${at.on * 2} = off screen when it was picked up)`);
      if (saved !== w.to) v.push(`the item shows at ${w.to} and is saved at ${saved}`);
      if (!w.seen) v.push("the dropped item isn't on screen");
      if (w.empty) v.push(`${w.empty} frames of the drag showed empty items (up to ${w.most})`);
      if (w.now.asked > w.now.may + 1) v.push(`after the drop ${w.now.asked} items are still asked (≤ ${w.now.may + 1})`);
      await shortBar();
      return v;
    });

    // A grid's glide moves its painted cards on the compositor: the scroller is composited (Chromium's OverflowScrolling), so
    // a frame of the glide changes a scroll offset instead of repainting the grid and laying every card's compositor layers
    // out again (Layerize: on a Library of playing previews, most of each ~17 ms frame on a 144 Hz screen). A transparent
    // scroller at device scale 1 isn't composited unless asked (Chromium keeps LCD text for it): index.css `.lib-scroll`.
    for (const [name, t, sel] of [["perf:gridScroll", "Library", ".lib-scroll"], ["perf:gridScroll:browse", "Browse", ".br-scroll"]]) {
      await cell(name, async () => {
        if (t === "Library") await perfSetup();
        return (t === "Browse" ? browseStub : (fn) => fn())(async () => {
          const v = [];
          await tab(t);
          for (let w = 0; w < 4000 && !(await js(`!!document.querySelector(${JSON.stringify(`${sel} .grid`)})`)); w += 100) await sleep(100);
          await sleep(500);
          const d = dbg();
          await d.sendCommand("DOM.enable"); await d.sendCommand("DOM.getDocument", { depth: 0 });
          const node = async (expr) => (await d.sendCommand("DOM.describeNode", { objectId: (await d.sendCommand("Runtime.evaluate", { expression: expr })).result.objectId })).node.backendNodeId;
          const scroller = await node(`document.querySelector(${JSON.stringify(sel)})`);
          const grid = await node(`document.querySelector(${JSON.stringify(`${sel} .grid`)})`);
          let tree = null;
          const onTree = (_e, m, p) => { if (m === "LayerTree.layerTreeDidChange" && p.layers) tree = p.layers; };
          d.on("message", onTree);
          await d.sendCommand("LayerTree.enable");
          for (let i = 0; i < 40 && !tree; i++) { if (i % 10 === 9) win.webContents.invalidate(); await sleep(100); }
          d.removeListener("message", onTree);
          const why = new Set();
          for (const l of (tree ?? []).filter((x) => x.backendNodeId === scroller))
            for (const r of (await d.sendCommand("LayerTree.compositingReasons", { layerId: l.layerId }).catch(() => ({}))).compositingReasonIds ?? []) why.add(r);
          await d.sendCommand("LayerTree.disable");
          // a glide from one wheel notch under a trace (the cell's vacuous-pass guard: it moved), with how often the grid repainted
          const evs = []; let done;
          const onMsg = (_e, m, p) => { if (m === "Tracing.dataCollected") evs.push(...p.value); else if (m === "Tracing.tracingComplete") done(); };
          d.on("message", onMsg);
          await d.sendCommand("Tracing.start", { traceConfig: { includedCategories: ["devtools.timeline"] }, transferMode: "ReportEvents" });
          const r = await wheelRun(sel, [{ deltaX: 0, deltaY: -120, wheelTicksX: 0, wheelTicksY: -1, hasPreciseScrollingDeltas: false }], 1200);
          const complete = new Promise((res) => { done = res; });
          await d.sendCommand("Tracing.end"); await complete; d.removeListener("message", onMsg);
          await js(`document.querySelector(${JSON.stringify(sel)}).scrollTop = 0`);
          const gridPaints = evs.filter((e) => e.name === "Paint" && e.args?.data?.nodeId === grid).length;
          console.log(`        ${sel}: ${tree?.length ?? 0} layers, the scroller's compositing reasons [${[...why].join(", ")}]; the glide moved ${r.moves} frames, the grid repainted ${gridPaints}×`);
          if (!tree) return ["no layer tree came — proved nothing"];
          if (r.room < 600 || r.moves < 10) return [`${sel} moved ${r.moves} frames (room ${r.room} px) — proved nothing`];
          if (!why.has("OverflowScrolling")) v.push(`${sel} doesn't scroll on the compositor (its layers' reasons: ${[...why].join(", ") || "none"})`);
          return v;
        });
      });
    }

    // A Browse card renders when what it shows changes: its still asked for (near the view), the still in, its gif mounted,
    // a hover. Not at each report of where it is once that changes nothing: a card whose still is in stops watching the
    // near band (components/nearScreen.ts), and a gif mounts in the one render its first sight on screen makes
    // (components/autoplay.ts useSeenOnce). Each report is a React render of every card it names, in a task of its own.
    await cell("perf:browseCards", () => browseStub(async () => {
      const SC = `document.querySelector(".br-scroll")`;
      const g = await js(`(() => { const s = ${SC}; return s ? { h: s.clientHeight, room: s.scrollHeight - s.clientHeight } : null; })()`);
      if (!g) return ["no Browse grid"];
      // every still asked for is in (loaded or failed): the cards near the view have nothing left to show
      const settled = async () => { for (let i = 0; i < 100; i++) { if (await js(`[...${SC}.querySelectorAll(".card:not(.skel-card) img.thumb:not(.anim)")].every((i) => !i.getAttribute("src") || i.complete)`)) return true; await sleep(100); } return false; };
      // one screen down (the top rows leave the near band, a screen and a half below enter it) and back
      const pass = async () => { for (const y of [g.h, 0]) { await js(`${SC}.scrollTop = ${y}`); await sleep(400); await settled(); await sleep(300); } };
      if (g.room < g.h) return [`the grid scrolls ${g.room} px, under a screen (${g.h}) — proved nothing`];
      await settled(); await pass(); await pass(); // every card the pass reaches has its still in, and a page it asked for landed
      const n0 = await js(`${SC}.querySelectorAll(".card:not(.skel-card)").length`);
      await js(`window.__rcWho = {}`);
      await pass();
      const scrolled = await js(`window.__rcWho["div.card"] ?? 0`);
      const n1 = await js(`${SC}.querySelectorAll(".card:not(.skel-card)").length`);
      // a hover over a card whose still is in: "On hover" shows the gif (the default order), which mounts once it's on screen
      const at = await js(`(() => { const s = ${SC}, b = s.getBoundingClientRect(); const on = [...s.querySelectorAll(".card:not(.skel-card)")].filter((e) => { const r = e.getBoundingClientRect(); return r.top >= b.top && r.bottom <= b.bottom; });
        const c = on.find((e) => !e.querySelector("img.anim")); if (!c) return { on: on.length }; const r = c.querySelector(".thumb-wrap").getBoundingClientRect(); return { x: Math.round(r.x + r.width / 2), y: Math.round(r.y + r.height / 2), on: on.length, key: c.dataset.key }; })()`);
      if (!at.on) return ["no loaded card fully on screen — proved nothing"];
      if (!at.key) return [`all ${at.on} cards on screen hold their gif with the pointer away from them ("Not hovered" is the still image)`];
      const rc0 = await js(`(window.__rcWho = {}, window.__rc.rendered)`);
      win.webContents.sendInputEvent({ type: "mouseMove", x: at.x, y: at.y }); await sleep(900);
      const hovered = await js(`window.__rcWho["div.card"] ?? 0`), saw = (await js(`window.__rc.rendered`)) - rc0;
      const gif = await js(`!!document.querySelector(${JSON.stringify(`.br-scroll .card[data-key="${at.key}"] img.anim`)})`);
      win.webContents.sendInputEvent({ type: "mouseMove", x: 2, y: 2 }); await sleep(300);
      console.log(`        ${n0} cards: the scroll pass rendered ${scrolled}, the hover ${hovered}${gif ? " (its gif mounted)" : ""}`);
      const v = [];
      if (n1 !== n0) v.push(`the list changed during the measured pass (${n0} → ${n1} cards) — proved nothing`);
      if (!gif) v.push("the hover mounted no gif — proved nothing");
      if (!(saw > 0)) v.push("React's commit hook counted no render over a hover that mounts a gif, so a count of 0 says nothing — proved nothing");
      if (scrolled > BR_SCROLL_RENDERS_MAX) v.push(`a scroll over cards whose stills are in rendered them ${scrolled}× (≤ ${BR_SCROLL_RENDERS_MAX})`);
      if (hovered > BR_HOVER_RENDERS_MAX) v.push(`a hover that mounts a card's gif rendered it ${hovered}× (≤ ${BR_HOVER_RENDERS_MAX}: the hover, the gif)`);
      return v;
    // the gif on hover, the still at rest: a cell before it (perf:barFarGlide) leaves the gif playing on every card on screen
    }, { gif: true, rc: true, settings: { previewOnHover: ["gif", "video", "image"], previewNotHovered: ["image", "gif", "video"] } }));

    // A fast wheel glide holds the Library's cards still (components/fastScroll.ts): while it moves the grid faster than about
    // a screen a second no preview <video> mounts or drops and no card takes the pointer resting over the grid, and a press
    // stops the glide without reaching the grid; once it slows, the cards on screen play. Each video mounted or dropped and
    // each hover's glow made Chromium lay out every compositor layer again (Layerize): the bursts of missed frames.
    // Both cells watch through these. PV_LOG (in the page, `g` and `sc` in scope): each <video> mounted (1) or dropped (-1)
    // under the scroller, with its card, whether that has the hover and whether the hold was on, and each card the pointer came
    // to (null: off them), the one it's on now first.
    // PV_READ: the same with each card's place in the list (read afterwards: nothing is laid out during the glide)
    const PV_LOG = `const card = (e) => e?.closest?.(".card") ?? null;
      let on = sc.querySelector(".card:is([data-hover], :hover)"); g.m = []; g.p = [[performance.now(), on]];
      const pv = (r) => { const t = performance.now(), c = card(r.target);
        for (const [l, d] of [[r.addedNodes, 1], [r.removedNodes, -1]]) for (const n of l) if (n.nodeName === "VIDEO") g.m.push([t, d, c, !!c?.matches("[data-hover], :hover"), sc.classList.contains("glide-fast")]); };
      document.addEventListener("mouseover", (e) => { const c = card(e.target); if (window[g.id] === g && c !== on) g.p.push([performance.now(), on = c]); }, true);`;
    const PV_READ = `(() => { const sc = document.querySelector(".lib-scroll"), y0 = sc.scrollTop - sc.getBoundingClientRect().top, ids = new Map();
      const id = (c) => { if (!c) return null; if (!ids.has(c)) { const b = c.getBoundingClientRect(); ids.set(c, { name: c.querySelector(".lib-title")?.dataset.title ?? "?", y: b.top + y0, h: b.height }); } return ids.get(c); };
      return { vh: sc.clientHeight, m: g.m.map(([t, d, c, h, held]) => [t, d, id(c), h, held]), p: g.p.map(([t, c]) => [t, id(c)?.name ?? null]) }; })()`;
    // the hand-overs of a card the pointer was on when the hold began, or had just left (its hover preview, back to its clip):
    // they wait until the list slows too. All through the hold, not only in a fast stretch past its first moments: when one
    // ends depends on how fast the machine seeks. (40 ms: what React had already queued as the hold began)
    const pvHanded = (g) => g.m.filter(([t, , c, , held]) => {
      if (!held || !c) return false;
      const from = g.s[g.s.findLastIndex(([ts, , f]) => ts <= t && !f) + 1]?.[0] ?? t;
      const i = g.p.findLastIndex(([tp, n]) => tp <= t && n === c.name);
      return i >= 0 && t - from > 40 && (g.p[i + 1]?.[0] ?? Infinity) > from - 500;
    });
    // what `changes` were: the card, when (into its fast stretch), on screen or not, hovered or when the pointer was on it last
    const pvTell = (g, changes, runs) => changes.slice(0, 12).map(([t, d, c, h]) => {
      const run = runs.find((r) => t >= r.from && t <= r.to), top = g.s.filter(([ts]) => ts <= t).at(-1)?.[1] ?? 0;
      const i = c ? g.p.findLastIndex(([tp, n]) => tp <= t && n === c.name) : -1, left = i >= 0 ? g.p[i + 1]?.[0] : null;
      return `${d > 0 ? "mounted" : "dropped"} ${c?.name ?? "?"} ${run ? `${(t - run.from).toFixed(0)} ms into a ${(run.to - run.from).toFixed(0)} ms stretch` : "between the fast stretches, the hold on"}, ${c && c.y + c.h > top && c.y < top + g.vh ? "on" : "off"} screen, ${h ? "hovered" : "not hovered"}, ${i < 0 ? "the pointer never on it" : `the pointer came ${(t - g.p[i][0]).toFixed(0)} ms${left && left <= t ? ` and left ${(t - left).toFixed(0)} ms` : ""} before`}`;
    });

    // the Library's cards wholly on screen and those of them with a preview <video>; `off`: cards wholly off screen that still
    // have one (`past`: the nearest one's distance past the view's edge, px); `own`: cards without the pointer that still play the wallpaper's own file (a hover's preview, never handed back)
    const VIDS = `(() => { const sc = document.querySelector(".lib-scroll"), r = sc.getBoundingClientRect(), cards = [...sc.querySelectorAll(".card.lib")];
      const box = cards.map((c) => c.getBoundingClientRect()), on = cards.filter((c, i) => box[i].top >= r.top && box[i].bottom <= r.bottom);
      const past = cards.flatMap((c, i) => { const d = Math.max(r.top - box[i].bottom, box[i].top - r.bottom); return d > 0 && c.querySelector("video") ? [d] : []; });
      return { on: on.length, video: on.filter((c) => c.querySelector("video")).length,
        off: past.length, ...(past.length ? { past: +Math.min(...past).toFixed(2), top: sc.scrollTop } : {}),
        own: cards.filter((c) => !c.matches("[data-hover], :hover") && [...c.querySelectorAll("video")].some((v) => v.src.includes("/media?"))).length }; })()`;
    const settledVids = async () => { let a = null; for (let w = 0; w < 80; w++) { a = await js(VIDS); if (a.on && a.video === a.on && !a.off && !a.own) break; await sleep(100); } return a; };
    const leftOver = (a) => [...(a.off ? [`${a.off} cards off screen keep a preview <video> once the list has slowed (the nearest ${a.past} px past the edge, the list at ${a.top} px)`] : []),
      ...(a.own ? [`${a.own} cards without the pointer still play the wallpaper's own file once the list has slowed`] : [])];

    await cell("perf:glideHold", async () => {
      const v = [];
      await perfSetup();
      await setSettings({ previewNotHovered: ["gif", "video", "image"], liveWallpaperBehindAllTabs: false });
      await win.loadURL(withToken(U + "/")); // the open page doesn't see a /settings POST
      for (let i = 0; i < 100; i++) { if (await js(`document.querySelectorAll('.lib-scroll .card.lib').length`) >= PERF_N) break; await sleep(100); }
      await js(PAGE);
      await resize(1400, 900);
      await tab("Library");
      // the pointer on the card nearest the grid's middle (its column's centre: the rows pass under it as the grid glides)
      const at = await js(`(() => { const sc = document.querySelector(".lib-scroll"); sc.scrollTop = 0; const b = sc.getBoundingClientRect();
        const mx = b.x + b.width / 2, my = b.y + b.height / 2; let best = null, d = Infinity;
        for (const c of sc.querySelectorAll(".card.lib")) { const r = c.getBoundingClientRect(); const dd = Math.hypot(r.x + r.width / 2 - mx, r.y + r.height / 2 - my); if (dd < d) { d = dd; best = r; } }
        return { x: Math.round(best.x + best.width / 2), y: Math.round(best.y + best.height / 2), room: sc.scrollHeight - sc.clientHeight }; })()`);
      let before = null;
      for (let w = 0; w < 80; w++) { before = await js(VIDS); if (before.on && before.video === before.on) break; await sleep(100); }
      if (!before.video) return [`no card on screen plays its preview before the glide (${JSON.stringify(before)}) — proved nothing`];
      win.webContents.sendInputEvent({ type: "mouseMove", x: at.x, y: at.y }); await sleep(400);
      const hovered = await js(`!!document.querySelector(".lib-scroll .card[data-hover] .thumb-wrap")`);
      await js(`(() => { const sc = document.querySelector(".lib-scroll"); const g = window.__gh = { id: "__gh", s: [], o: [], clicks: 0 }; let last = null; ${PV_LOG}
        const tick = () => { if (window.__gh !== g) return; g.s.push([performance.now(), sc.scrollTop, sc.classList.contains("glide-fast")]); requestAnimationFrame(tick); }; requestAnimationFrame(tick);
        g.mo = new MutationObserver((rs) => { for (const r of rs) pv(r); });
        g.mo.observe(sc, { childList: true, subtree: true });
        sc.addEventListener("mouseover", (e) => { const w = e.target.closest?.(".thumb-wrap"); if (w && w !== last) { last = w; g.o.push(performance.now()); } }, true);
        addEventListener("click", () => { if (window.__gh === g) g.clicks++; }); })()`);
      const notches = async (n) => { for (let i = 0; i < n; i++) { win.webContents.sendInputEvent({ type: "mouseWheel", x: at.x, y: at.y, canScroll: true, deltaX: 0, deltaY: -120, wheelTicksX: 0, wheelTicksY: -1, hasPreciseScrollingDeltas: false }); await sleep(30); } };
      await notches(10);
      await sleep(3000);
      // a second fast glide, pressed mid-way: it stops there and the press reaches nothing
      await notches(8);
      await sleep(350);
      const pressAt = await js(`performance.now()`);
      win.webContents.sendInputEvent({ type: "mouseDown", x: at.x, y: at.y, button: "left", clickCount: 1 });
      await sleep(60);
      win.webContents.sendInputEvent({ type: "mouseUp", x: at.x, y: at.y, button: "left", clickCount: 1 });
      await sleep(600);
      const g = await js(`(() => { const g = window.__gh; g.mo.disconnect(); window.__gh = null; return { s: g.s, o: g.o, clicks: g.clicks, ...${PV_READ} }; })()`);
      const after = await settledVids();
      win.webContents.sendInputEvent({ type: "mouseMove", x: 2, y: 2 });
      await js(`document.querySelector(".lib-scroll").scrollTop = 0`);
      // the stretches the grid moved faster than FAST (px per ms over the last WIN ms: a frame the page missed doesn't cut
      // one short; the glide holds from 1 and lets go below 0.5), each less its first LAG ms (an intersection seen just
      // before the glide got fast is told a frame later)
      const FAST = 1.5, LAG = 120, WIN = 40;
      const runs = []; let cur = null;
      for (let i = 1, j = 0; i < g.s.length; i++) {
        const [t, y] = g.s[i];
        while (j < i - 1 && t - g.s[j + 1][0] >= WIN) j++;
        const [t0, y0] = g.s[j], [tp, yp] = g.s[i - 1];
        if (t < pressAt && t > t0 && Math.abs(y - y0) / (t - t0) >= FAST) { if (!cur) runs.push(cur = { from: tp, to: t, px: 0 }); cur.to = t; cur.px += Math.abs(y - yp); } else cur = null;
      }
      const inFast = (t) => runs.some((r) => t >= r.from + LAG && t <= r.to);
      const fastMs = runs.reduce((a, r) => a + Math.max(0, r.to - r.from - LAG), 0), fastPx = runs.reduce((a, r) => a + r.px, 0);
      const handed = pvHanded(g), mounts = g.m.filter((e) => inFast(e[0]) || handed.includes(e)), overs = g.o.filter(inFast);
      const yPress = g.s.filter(([t]) => t <= pressAt + 100).at(-1)?.[1], moved = g.s.filter(([t]) => t > pressAt + 100).map(([, y]) => y).filter((y) => y !== yPress);
      console.log(`        ${runs.length} fast stretches, ${fastMs.toFixed(0)} ms, ${fastPx.toFixed(0)} px (room ${at.room}); in them ${mounts.filter(([, d]) => d > 0).length} videos mounted, ${mounts.filter(([, d]) => d < 0).length} dropped, ${overs.length} cards hovered; all through ${g.m.length} video changes, ${g.o.length} hovers; the press: ${moved.length} frames moved after it, ${g.clicks} clicks reached the page; on screen before ${JSON.stringify(before)}, after ${JSON.stringify(after)}`);
      for (const l of pvTell(g, mounts, runs)) console.log(`        ${l}`);
      if (fastMs < 300 || fastPx < 600) return [`the glide moved fast for ${fastMs.toFixed(0)} ms, ${fastPx.toFixed(0)} px (≥ 300 ms and 600 px needed) — proved nothing`];
      if (!hovered) v.push("the pointer wasn't over a card before the glide — the hover check proved nothing");
      if (mounts.length) v.push(`${mounts.length} preview videos mounted or dropped while the glide moved fast (none: they wait until it slows)`);
      if (overs.length) v.push(`${overs.length} cards took the resting pointer while the glide moved fast (none until it slows)`);
      if (moved.length) v.push(`a press during the fast glide didn't stop it: ${moved.length} frames moved after it`);
      if (g.clicks) v.push(`a press during the fast glide reached the page (${g.clicks} clicks): it only stops the glide`);
      if (after.video < after.on) v.push(`after the glide only ${after.video} of the ${after.on} cards on screen play their preview`);
      v.push(...leftOver(after));
      return v;
    });

    // A native scroll (a touchpad's precise, fractional wheel events: the page never glides it) is held still too once it's
    // fast: slow first (cards that pass play their preview), then fast, then stopped (the hold lets go).
    await cell("perf:glideHold:native", async () => {
      const v = [];
      await perfSetup();
      await setSettings({ previewNotHovered: ["gif", "video", "image"], liveWallpaperBehindAllTabs: false });
      await win.loadURL(withToken(U + "/"));
      for (let i = 0; i < 100; i++) { if (await js(`document.querySelectorAll('.lib-scroll .card.lib').length`) >= PERF_N) break; await sleep(100); }
      await js(PAGE);
      await resize(1400, 900);
      await tab("Library");
      const at = await js(`(() => { const sc = document.querySelector(".lib-scroll"); sc.scrollTop = 0; const b = sc.getBoundingClientRect();
        const mx = b.x + b.width / 2, my = b.y + b.height / 2; let best = null, d = Infinity;
        for (const c of sc.querySelectorAll(".card.lib")) { const r = c.getBoundingClientRect(); const dd = Math.hypot(r.x + r.width / 2 - mx, r.y + r.height / 2 - my); if (dd < d) { d = dd; best = r; } }
        return { x: Math.round(best.x + best.width / 2), y: Math.round(best.y + best.height / 2), room: sc.scrollHeight - sc.clientHeight }; })()`);
      let before = null;
      for (let w = 0; w < 80; w++) { before = await js(VIDS); if (before.on && before.video === before.on) break; await sleep(100); }
      if (!before.video) return [`no card on screen plays its preview before the scroll (${JSON.stringify(before)}) — proved nothing`];
      win.webContents.sendInputEvent({ type: "mouseMove", x: at.x, y: at.y }); await sleep(400);
      await js(`(() => { const sc = document.querySelector(".lib-scroll"); const g = window.__gn = { id: "__gn", s: [], o: [], w: [] }; let last = null; ${PV_LOG}
        addEventListener("wheel", (e) => { if (window.__gn === g) g.w.push([performance.now(), e.timeStamp]); }, { passive: true });
        const tick = () => { if (window.__gn !== g) return; g.s.push([performance.now(), sc.scrollTop, sc.classList.contains("glide-fast")]); requestAnimationFrame(tick); }; requestAnimationFrame(tick);
        g.mo = new MutationObserver((rs) => { for (const r of rs) pv(r); });
        g.mo.observe(sc, { childList: true, subtree: true });
        sc.addEventListener("mouseover", (e) => { const w = e.target.closest?.(".thumb-wrap"); if (w && w !== last) { last = w; g.o.push(performance.now()); } }, true); })()`);
      // a two-finger swipe: a finger moving at `v` px per ms, each event the travel since the last one, about one a frame.
      // The page takes one a frame at most, and what is sent faster queues up in the browser for seconds (nothing merges it, as
      // it does a real touchpad's): each event would then arrive late, whatever the page did. So no more than OUT are on their
      // way. `sends`: when each was sent, how long after it was due, and whether it waited for one of OUT to be taken up.
      // `frozen`: when this loop didn't run at all (this process was held up: it sends the events and passes them on)
      const OUT = 3, PACE = 14, sends = [], frozen = [];
      let seen = 0, asking = false;
      const swipe = async (ms, v) => {
        const t0 = performance.now(); let last = t0 - PACE, tick = t0, waited = false, n = 0;
        for (let now; (now = performance.now()) - t0 < ms; await sleep(4)) {
          if (now - tick > 20) frozen.push([tick, now]);
          tick = now;
          if (!asking) { asking = true; js(`window.__gn.w.length`).then((k) => { seen = k; asking = false; }); }
          if (sends.length - seen >= OUT) { waited = true; continue; }
          if (now - last < PACE) continue;
          const dy = Math.floor(v * (now - last) * (1 + 0.37 * Math.sin(n++ / 3))) + 0.31; // never a whole number (a notch)
          win.webContents.sendInputEvent({ type: "mouseWheel", x: at.x, y: at.y, canScroll: true, deltaX: 0, deltaY: -dy, wheelTicksX: 0, wheelTicksY: -dy / 120, hasPreciseScrollingDeltas: true });
          sends.push({ at: now, late: now - last - PACE, waited });
          last = now; waited = false;
        }
      };
      const t0 = await js(`performance.now()`);
      await swipe(2500, 0.12); // slow
      const tSlow = await js(`performance.now()`);
      await sleep(500);
      const tFast0 = await js(`performance.now()`);
      const nSlow = sends.length;
      await swipe(1000, 3.4); // fast
      // under load the last events arrive late: wait until the offset has held still for a second
      for (let w = 0, still = 0, y0 = -1; w < 60 && still < 4; w++) { await sleep(300); const y = await js(`document.querySelector(".lib-scroll").scrollTop`); still = y === y0 ? still + 1 : 0; y0 = y; }
      const g = await js(`(() => { const g = window.__gn; g.mo.disconnect(); window.__gn = null; return { s: g.s, o: g.o, w: g.w, ...${PV_READ} }; })()`);
      const after = await settledVids();
      win.webContents.sendInputEvent({ type: "mouseMove", x: 2, y: 2 });
      await js(`document.querySelector(".lib-scroll").scrollTop = 0`);
      // the stretches the grid moved faster than FAST (px per ms over the last WIN ms), each less its first LAG ms (as
      // perf:glideHold); the page's own scroll animation carries a swipe on after its last event, so they end where they end
      const FAST = 1.5, LAG = 180, WIN = 40; // LAG: the hold starts after a native scroll's first ~40 ms window, then the observers' next report
      const runs = []; let cur = null;
      for (let i = 1, j = 0; i < g.s.length; i++) {
        const [t, y] = g.s[i];
        while (j < i - 1 && t - g.s[j + 1][0] >= WIN) j++;
        const [t0w, y0] = g.s[j], [tp, yp] = g.s[i - 1];
        if (t >= tFast0 && t > t0w && Math.abs(y - y0) / (t - t0w) >= FAST) { if (!cur) runs.push(cur = { from: tp, to: t, px: 0 }); cur.to = t; cur.px += Math.abs(y - yp); } else cur = null;
      }
      const inFast = (t) => runs.some((r) => t >= r.from + LAG && t <= r.to);
      const fastMs = runs.reduce((a, r) => a + Math.max(0, r.to - r.from - LAG), 0), fastPx = runs.reduce((a, r) => a + r.px, 0);
      const inSlow = (t) => t >= t0 && t <= tSlow;
      const slowPx = (() => { const a = g.s.filter(([t]) => inSlow(t)); return a.length ? a.at(-1)[1] - a[0][1] : 0; })();
      const fastS = g.s.filter(([t]) => inFast(t)), held = fastS.filter(([, , f]) => f).length;
      const slowHeld = g.s.filter(([t, , f]) => inSlow(t) && f).length;
      const handed = pvHanded(g), changed = g.m.filter((e) => inFast(e[0]) || handed.includes(e)), mounted = changed.filter(([, d]) => d > 0).length, dropped = changed.length - mounted;
      const overs = g.o.filter(inFast).length, slowMounts = g.m.filter(([t, d]) => inSlow(t) && d > 0).length;
      const stopAt = g.s.filter(([t, y], i) => t >= tFast0 && i && g.s[i - 1][1] !== y).at(-1)?.[0] ?? tFast0;
      const letGo = g.s.find(([t, , f]) => t >= (runs.at(-1)?.to ?? tFast0) && !f)?.[0];
      // the fast swipe's pauses longer than the hold waits for the next scroll event (hooks/useSmoothScroll.ts NATIVE_GAP): it
      // lets go in one, rightly if the finger paused too. Late input = this probe's process was held up for so much of the pause
      // that without it there would have been none, and the page made its frames all through: nothing in the run counts. Any
      // other pause is the app's, also one in which nothing was sent because the page hadn't taken up the events before
      const GAP = 100, off = g.w.length ? g.w[0][1] - sends[0].at : 0; // an event's timeStamp is when it was sent: the two clocks
      const wf = g.w.map(([t, ts], i) => ({ t, ts, ...sends[i] })).slice(nSlow);
      const pauses = wf.slice(1).map((e, i) => {
        const from = wf[i].t, took = e.t - from;
        const held = frozen.reduce((n, [a, b]) => n + Math.max(0, Math.min(b + off, e.t) - Math.max(a + off, from)), 0);
        const fr = [from, ...g.s.map(([t]) => t).filter((t) => t > from && t < e.t), e.t], frame = Math.max(...fr.slice(1).map((t, k) => t - fr[k]));
        return { ...e, from, took, held, frame, apart: e.ts - wf[i].ts, input: took - held <= GAP && frame <= GAP };
      }).filter((p) => p.took > GAP && p.from < stopAt);
      const lateInput = pauses.filter((p) => p.input);
      const say = (p) => `${p.took.toFixed(0)} ms at +${(p.from - tFast0).toFixed(0)} (${p.input ? "late input" : "the app's"}: this probe held up for ${p.held.toFixed(0)} ms of it, the page's longest frame ${p.frame.toFixed(0)} ms; the event after it sent ${p.apart.toFixed(0)} ms after the one before, ${p.late.toFixed(0)} ms late${p.waited ? `, having waited for one of ${OUT} to be taken up` : ""})`;
      { const tr = []; let pf = null; for (const [t, y, f] of g.s) if (t >= tFast0 && f !== pf) { tr.push(`${f ? "on" : "off"}@${(t - tFast0).toFixed(0)}/${y.toFixed(0)}`); pf = f; } console.log(`        hold: ${tr.join(" ")}; stretches ${runs.map((r) => `${(r.from - tFast0).toFixed(0)}-${(r.to - tFast0).toFixed(0)}`).join(" ")}; last move ${(stopAt - tFast0).toFixed(0)}`); }
      console.log(`        slow ${slowPx.toFixed(0)} px in ${(tSlow - t0).toFixed(0)} ms: ${slowMounts} videos mounted, hold on ${slowHeld} frames; ${runs.length} fast stretches, ${fastMs.toFixed(0)} ms, ${fastPx.toFixed(0)} px (room ${at.room}): ${mounted} mounted, ${dropped} dropped, ${overs} hovered, hold on ${held} of ${fastS.length} frames; hold let go ${letGo ? (letGo - stopAt).toFixed(0) : "never"} ms after the last move; ${g.w.length} wheel events, the fast ones taken up at most ${Math.max(0, ...wf.map((e) => e.t - e.ts)).toFixed(0)} ms after they were sent, pauses over ${GAP} ms: ${pauses.map(say).join(", ") || "none"}; on screen after ${JSON.stringify(after)}`);
      for (const l of pvTell(g, changed, runs)) console.log(`        ${l}`);
      if (g.w.length !== sends.length) return [`${g.w.length} of ${sends.length} wheel events reached the page: which ones paused can't be told — proved nothing`];
      if (lateInput.length) return [`the probe's own input came late: ${lateInput.map(say).join(", ")}, longer than the hold waits (${GAP} ms) — proved nothing`];
      if (fastMs < 150 || fastPx < 500) return [`the native swipe moved fast for ${fastMs.toFixed(0)} ms, ${fastPx.toFixed(0)} px (≥ 150 ms and 500 px needed) — proved nothing`];
      if (slowPx < 200) return [`the slow swipe moved ${slowPx.toFixed(0)} px (≥ 200 needed) — proved nothing`];
      if (mounted + dropped) v.push(`${mounted} preview videos mounted and ${dropped} dropped while a native scroll moved fast (none: they wait until it slows)`);
      if (overs) v.push(`${overs} cards took the resting pointer while a native scroll moved fast (none until it slows)`);
      if (held < fastS.length * 0.7) v.push(`the scroller carried .glide-fast on only ${held} of ${fastS.length} frames of the fast native scroll`);
      if (slowHeld) v.push(`a slow native scroll was held still for ${slowHeld} frames (it must mount the cards that pass)`);
      if (!slowMounts) v.push("a slow native scroll mounted no preview video for the cards that passed");
      if (!letGo || letGo - stopAt > 400) v.push(`the hold let go ${letGo ? (letGo - stopAt).toFixed(0) + " ms" : "never"} after the scroll stopped (≤ 400 ms)`);
      if (after.video < after.on) v.push(`after the scroll only ${after.video} of the ${after.on} cards on screen play their preview`);
      v.push(...leftOver(after));
      return v;
    });

    await cell("perf:restControls", async () => {
      const v = [];
      await perfSetup();
      await setSettings({ previewNotHovered: ["gif", "video", "image"], liveWallpaperBehindAllTabs: false });
      await win.loadURL(withToken(U + "/")); // the open page doesn't see a /settings POST
      for (let i = 0; i < 100; i++) { if (await js(`document.querySelectorAll('.lib-scroll .card.lib').length`) >= PERF_N) break; await sleep(100); }
      await js(PAGE);
      await resize(1400, 900);
      await tab("Library");
      // off every card, past a hovered card's fade-out (its controls stay painted through it)
      win.webContents.sendInputEvent({ type: "mouseMove", x: 2, y: 2 }); await sleep(500);
      // the hover-only controls of every card on screen (and the empty-download badge, held for every Workshop card)
      const REST = `(() => { const sc = document.querySelector(".lib-scroll"), r = sc.getBoundingClientRect();
        const on = [...sc.querySelectorAll(".card.lib")].filter((c) => { const b = c.getBoundingClientRect(); return b.top >= r.top && b.bottom <= r.bottom; });
        const ctl = on.flatMap((c) => [...c.querySelectorAll(".del, .pl-toggle:not(.on), .card-incomplete:not(.on)")]);
        return { cards: on.length, video: on.filter((c) => c.querySelector("video")).length, ctl: ctl.length,
          painted: ctl.filter((e) => getComputedStyle(e).visibility !== "hidden").map((e) => e.className) }; })()`;
      let rest = null;
      for (let w = 0; w < 80; w++) { rest = await js(REST); if (rest.cards && rest.video === rest.cards) break; await sleep(100); }
      console.log(`        at rest: ${rest.cards} cards on screen, ${rest.video} playing their preview, ${rest.ctl} hover-only controls, ${rest.painted.length} of them painted`);
      if (!rest.video) return [`no card on screen plays its preview (${JSON.stringify(rest)}) — proved nothing`];
      if (!rest.ctl) return ["no hover-only control on screen — proved nothing"];
      if (rest.painted.length) v.push(`${rest.painted.length} of ${rest.ctl} hover-only controls are painted at rest (${[...new Set(rest.painted)].join(", ")}): each is a paint chunk over a playing preview that every full Layerize sorts`);
      // the look kept: a hover fades the trash in and a leave fades it out (visible through every frame of both fades)
      const at = await js(`(() => { const sc = document.querySelector(".lib-scroll"), r = sc.getBoundingClientRect();
        const c = [...sc.querySelectorAll(".card.lib:not(.playing)")].find((x) => { const b = x.getBoundingClientRect(); return b.top >= r.top + 40 && b.bottom <= r.bottom - 40; });
        c.dataset.rcProbe = ""; const b = c.querySelector(".thumb-wrap").getBoundingClientRect(); return { x: Math.round(b.x + b.width / 2), y: Math.round(b.y + b.height / 3) }; })()`);
      const SAMPLE = (ms) => `new Promise((res) => { const e = document.querySelector("[data-rc-probe] .del"), s = [], t0 = performance.now();
        const f = () => { const cs = getComputedStyle(e); s.push([+cs.opacity, cs.visibility]); if (performance.now() - t0 < ${ms}) requestAnimationFrame(f); else res(s); }; requestAnimationFrame(f); })`;
      const fade = async (x, y) => { const p = js(SAMPLE(450)); await sleep(30); win.webContents.sendInputEvent({ type: "mouseMove", x, y }); return p; };
      const inS = await fade(at.x, at.y), outS = await fade(2, 2);
      await js(`delete document.querySelector("[data-rc-probe]").dataset.rcProbe`);
      const mid = (s) => s.filter(([o]) => o > 0.05 && o < 0.95).length;
      const seenWhile = (s) => s.filter(([o, vis]) => o > 0.01 && vis !== "visible").length;
      console.log(`        hover: ${mid(inS)} in-between frames, ends ${JSON.stringify(inS.at(-1))}; leave: ${mid(outS)} in-between frames, ends ${JSON.stringify(outS.at(-1))}`);
      if (inS.at(-1)?.[0] < 0.95 || inS.at(-1)?.[1] !== "visible") v.push(`a hovered card's trash isn't shown (${JSON.stringify(inS.at(-1))})`);
      if (!mid(inS)) v.push("a hover shows the trash at once: it fades in");
      if (!mid(outS)) v.push("a leave drops the trash at once: it fades out");
      if (seenWhile(inS) + seenWhile(outS)) v.push(`${seenWhile(inS) + seenWhile(outS)} frames of the trash's fade aren't painted (visibility hidden while its opacity shows it)`);
      if (outS.at(-1)?.[1] !== "hidden") v.push(`the trash is still painted after the leave's fade (${JSON.stringify(outS.at(-1))})`);
      return v;
    });

    await cell("perf:restControlsTab", async () => {
      const v = [];
      await perfSetup();
      await setSettings({ previewNotHovered: ["gif", "video", "image"], liveWallpaperBehindAllTabs: false });
      await win.loadURL(withToken(U + "/"));
      for (let i = 0; i < 100; i++) { if (await js(`document.querySelectorAll('.lib-scroll .card.lib').length`) >= PERF_N) break; await sleep(100); }
      await js(PAGE);
      await resize(1400, 900);
      await tab("Library");
      // off every card and not tabbing (a pointer press ends it: hooks/focusRing.ts)
      win.webContents.sendInputEvent({ type: "mouseMove", x: 2, y: 2 });
      await js(`document.body.dispatchEvent(new PointerEvent("pointerdown", { bubbles: true })), 1`); await sleep(500);
      // focus inside a card on screen with no control showing (its picture, made focusable for the probe), then Tab: the
      // keyboard reaches the card's own controls, hover-only or not, and shows them as a hover does
      const ok = await js(`(() => { const sc = document.querySelector(".lib-scroll"), r = sc.getBoundingClientRect();
        const c = [...sc.querySelectorAll(".card.lib:not(.playing)")].find((x) => { const b = x.getBoundingClientRect(); return b.top >= r.top && b.bottom <= r.bottom && !x.querySelector(".pl-toggle.on"); });
        if (!c) return false; c.dataset.rcTab = ""; const w = c.querySelector(".thumb-wrap"); w.tabIndex = -1; w.focus(); return document.activeElement === w; })()`);
      if (!ok) return ["no card on screen to focus — proved nothing"];
      const READ = `(() => { const c = document.querySelector("[data-rc-tab]"), a = document.activeElement, cs = getComputedStyle(a);
        return { inCard: c.contains(a), cls: a.className?.baseVal ?? a.className, vis: cs.visibility, op: +cs.opacity,
          restPainted: [...document.querySelectorAll(".lib-scroll .card.lib:not([data-rc-tab]) :is(.del, .pl-toggle:not(.on))")].filter((e) => getComputedStyle(e).visibility !== "hidden").length }; })()`;
      const tabKey = async () => { win.webContents.sendInputEvent({ type: "keyDown", keyCode: "Tab" }); win.webContents.sendInputEvent({ type: "keyUp", keyCode: "Tab" }); await sleep(400); return js(READ); };
      const one = await tabKey(), two = await tabKey();
      console.log(`        Tab: ${JSON.stringify(one)}; Tab: ${JSON.stringify(two)}`);
      for (const [want, got] of [["pl-toggle", one], ["del", two]]) {
        if (!got.inCard || got.cls !== want) v.push(`Tab from the card's picture lands on ${got.inCard ? got.cls : "something outside the card"} (its ${want} expected)`);
        else if (got.vis !== "visible" || got.op < 0.95) v.push(`the card's ${want} has the keyboard's focus but isn't shown (visibility ${got.vis}, opacity ${got.op})`);
      }
      // a press ends tabbing: every hover-only control is unpainted again
      await js(`document.body.dispatchEvent(new PointerEvent("pointerdown", { bubbles: true })), 1`); await sleep(500);
      const after = await js(`(() => { const c = document.querySelector("[data-rc-tab]"); delete c.dataset.rcTab; c.querySelector(".thumb-wrap").removeAttribute("tabindex"); document.activeElement?.blur?.();
        // the cards on screen (one content-visibility skips holds its fade-out until it is drawn again)
        const sc = document.querySelector(".lib-scroll"), r = sc.getBoundingClientRect();
        const on = [...sc.querySelectorAll(".card.lib")].filter((x) => { const b = x.getBoundingClientRect(); return b.bottom > r.top && b.top < r.bottom; });
        return on.flatMap((x) => [...x.querySelectorAll(".del, .pl-toggle:not(.on)")]).filter((e) => getComputedStyle(e).visibility !== "hidden").length; })()`);
      if (after) v.push(`${after} hover-only controls on screen stay painted after a press ended the tabbing`);
      return v;
    });

    // ---- the grid's column fit (hooks/useGridFit.ts) ----
    for (const [name, aspect] of [["grid:boot", "1:1"], ["grid:boot:wide", "16:9"]]) await cell(name, async () => {
      const v = [];
      await setSettings({ thumbnailAspect: aspect, cardSize: "Medium", previewNotHovered: ["image", "gif", "video"], liveWallpaperBehindAllTabs: false });
      await perfSetup();
      await resize(1400, 900);
      const d = dbg(); await d.sendCommand("Page.enable");
      const { identifier } = await d.sendCommand("Page.addScriptToEvaluateOnNewDocument", { source: GRID_REC });
      try {
        await win.loadURL(withToken(U + "/"));
        for (let i = 0; i < 100; i++) { if (await js(`document.querySelectorAll('.lib-scroll .card.lib').length`) >= PERF_N) break; await sleep(100); }
        await sleep(1500);
      } finally { await d.sendCommand("Page.removeScriptToEvaluateOnNewDocument", { identifier }); }
      await js(PAGE);
      const f = await js(`window.__gb.stop(); window.__gb.frames`);
      // a count is painted when two frames in a row start with it (one that a frame's ResizeObserver replaced never was)
      const painted = [];
      for (let i = 1; i < f.length; i++) {
        const a = f[i - 1], b = f[i];
        if (a.cards && b.cards && a.el === b.el && a.cols === b.cols && painted.at(-1) !== a.cols) painted.push(a.cols);
      }
      const fin = await js(`document.querySelector(".lib-scroll")?.style.getPropertyValue("--cols") ?? null`);
      console.log(`        ${f.length} frames sampled; column counts painted with cards: ${JSON.stringify(painted.map((c) => c || "(stylesheet default)"))}; final inline --cols ${JSON.stringify(fin)}`);
      if (!painted.length) return ["no frame painted the grid with cards — proved nothing"];
      if (!fin) v.push("the Library's grid has no fitted --cols after boot — the fit never bound");
      if (painted.includes("")) v.push("the grid painted with the stylesheet's default column count before any fit");
      if (painted.length > 1) v.push(`the first painted column count isn't the final one: ${painted.map((c) => c || "default").join(" → ")}`);
      // bound: a resize refits it (sizes whose fits differ: one of them may equal the boot size's, and two shapes of window
      // can fit the same count — 1920×1080 and 800×600 both take 6 widescreen columns — so a wide, short one too)
      const cols = () => js(`document.querySelector(".lib-scroll")?.style.getPropertyValue("--cols") ?? null`);
      await resize(1920, 1080); const wide = await cols();
      await resize(800, 600); const narrow = await cols();
      await resize(2400, 520); const band = await cols();
      console.log(`        after a resize: 1920×1080 → --cols ${JSON.stringify(wide)}, 800×600 → ${JSON.stringify(narrow)}, 2400×520 → ${JSON.stringify(band)}`);
      if (!wide || !narrow || !band || new Set([wide, narrow, band]).size < 2) v.push(`resizing to 1920×1080, 800×600 and 2400×520 left --cols at ${JSON.stringify(wide)} / ${JSON.stringify(narrow)} / ${JSON.stringify(band)} (the fit isn't observing the grid)`);
      await resize(1400, 900);
      await setSettings({ thumbnailAspect: "1:1" });
      return v;
    });
    // A docked item sidebar takes columns, not card size: the card width with it open stays within GRID_TOL of the width
    // without it, and the cards still fill the row (no edge gap wider than the grid's gap). (The Workshop filter column:
    // probe-filters wf:cardSize.)
    const PANEL_SIZES = [[1920, 1080], [1100, 700]];
    // a fresh page on the Square settings grid:boot leaves (the open page doesn't see a /settings POST); by each cell's whole
    // name: on a parallel stack ONLY.test answers by the name's hash (cell-filter.js), not by a prefix
    if (!ONLY || PANEL_SIZES.some(([w, h]) => ONLY.test(`grid:panel:${w}x${h}`))) {
      await setSettings({ thumbnailAspect: "1:1", cardSize: "Medium", previewNotHovered: ["image", "gif", "video"], liveWallpaperBehindAllTabs: false });
      await perfSetup(); // grid:boot's full library: the row the sidebar takes columns from
      // the Library's filter column closed, so no panel docks before the sidebar: a fresh profile shows it docked, and an
      // earlier cell's item sidebar otherwise remembers it closed
      await js(`localStorage.setItem("liascape.libFilterHidden", "true"); true`);
      await win.loadURL(withToken(U + "/"));
      for (let i = 0; i < 100; i++) { if (await js(`document.querySelectorAll('.lib-scroll .card.lib').length`) >= 8) break; await sleep(100); }
      await js(PAGE); await sleep(800);
    }
    for (const [w, h] of PANEL_SIZES) {
      await cell(`grid:panel:${w}x${h}`, async () => {
        const v = [];
        await resize(w, h); await tab("Library");
        win.webContents.sendInputEvent({ type: "mouseMove", x: 2, y: 2 }); await sleep(300);
        const geo = () => page(GRID_GEO(".lib-scroll"));
        const g0 = await geo();
        if (!g0) return ["no Library grid — proved nothing"];
        if (!(await js(`document.querySelector(".lib-scroll").style.getPropertyValue("--cols")`))) return ["the grid has no fitted --cols (see grid:boot) — proved nothing"];
        await page(`const c = document.querySelector(".card.lib .thumb-wrap"); const r = c.getBoundingClientRect();
          c.dispatchEvent(new MouseEvent("contextmenu", { bubbles: true, cancelable: true, clientX: r.x + 10, clientY: r.y + 10 }));`);
        await sleep(800);
        const g1 = await geo();
        const open = await js(`!!document.querySelector(".side-panel:not(.closing)")`);
        await page(`document.querySelector(".side-panel [data-side-close]")?.click();`); await sleep(700);
        const g2 = await geo();
        const show = (g) => `${g.cols} × ${g.w.toFixed(1)} px (margins ${g.ml}/${g.mr}, edge gaps ${g.lgap.toFixed(1)}/${g.rgap.toFixed(1)})`;
        console.log(`        no panel ${show(g0)}; item sidebar ${show(g1)}; closed again ${show(g2)}`);
        if (!open || !(g1.mr > 0)) return [`the item sidebar didn't dock (open ${open}, grid margin-right ${g1.mr}) — proved nothing`];
        v.push(...gridSame("item sidebar", g0, g1));
        if (g2.cols !== g0.cols || Math.abs(g2.w - g0.w) > 0.5) v.push(`closing the sidebar left ${show(g2)}, not the ${show(g0)} it started at`);
        return v;
      });
    }
    await resize(1400, 900);
  } catch (e) {
    results.push({ name: "setup", v: [e.message] });
    console.log(`ERROR setup: ${e.message}`);
  }
  const fail = results.filter((r) => r.v.length).length;
  console.log(`LAYOUT pass=${results.length - fail} fail=${fail}`);
  fs.writeFileSync(path.join(OUT, "layout.json"), JSON.stringify(results, null, 1));
  app.exit(fail ? 1 : 0);
});
