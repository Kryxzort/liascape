// The progress line of the library's background operations, its words on the Library's status line (the playlist bar's head)
// and every other tab's messages beside what they're about —
// `scripts/test-ui-matrix.sh --probe probe-libops.js` (the matrix's hermetic stack: private backend + headless liascape-player +
// this tree's UI). The line (app/ui/src/components/LibraryOpsLine.tsx) and the words (BarStatus.tsx) are driven by a real
// operation: three imported 1280×720 videos get their full clips, then "Video preview quality" changes and the backend's sweep
// re-makes them (Web/ClipStore.cs, WS library-ops). Several operations at once and a status message come through the debug
// bridge (`?debug`: liascapeDbg.ops / .status — the store's own setters, as the library-ops event and a status line set them).
//   libops:motion    it appears after the change settles and fades in; the status slot reads "Making Low previews n / total"
//                    (fading in over the Library's hint, out at the end; no tab hangs under the bar); the line says it to a
//                    screen reader; the fill eases to each count while a highlight sweeps along it; at the end it fades out
//   libops:noGlow    "Glow effects" off: the fill's glow goes; "Wallpaper behind every tab" (bg-live): a dark track under
//                    the fill, the words on the top bar's own translucent fill
//   libops:noMotion  "Smooth window animations" off: the line and the words fade in and out in place (opacity only, in-between
//                    frames, nothing moves), the fill steps (no ease), no sweep
//   libops:hold      on the Settings tab a quality change waits (well past its settle, nothing runs); switching to the
//                    Library starts it and the line shows (App.tsx holds the sweep while Settings shows: ClipStore.HoldSweep)
//   libops:resync    a page opened mid-operation shows the line at once (GET /library/ops)
//   libops:browse    while an operation runs, switching to Browse fades the line out where it is (no run to the end) and Browse
//                    shows neither it nor its words; back on the Library they fade in again
//   libops:status    the slot's order: a status message, else the operation's words (the Library, Settings), else the Library's
//                    hint; each change cross-fades (the old line fades out while the new fades in); the controls right of
//                    the slot never move; below 1000 px the count alone, the full wording in its tooltip
//   libops:toggle    a wallpaper playing and an operation running: the words show the operation and are a toggle ("Show what's
//                    playing", the first of two dots); a click and Enter flip them to the now-playing line and back,
//                    cross-fading (motion on and off); the pick lasts while counts move; a timed message shows over both for
//                    its 5 s; the operation's end brings the now-playing line back, plain
//   libops:edge      the top bar's bottom border shows nowhere along the edge row while the operations' line (Library) or the
//                    load bar (Browse) runs (the row as drawn = the row with the border taken away, everything held still), and
//                    across the row when neither does — with and without the wallpaper behind every tab. Pictures
//                    libops-edge-*.png (8× zoomed)
//   libops:combined  three operations at once: one line, its fill the sum of done over the sum of total; the words name the one
//                    that started first with its own count and "· +2 more" (narrow: "+2"), the line's accessible name lists all
//                    three; counts moving never switch the named one; when it ends the words cross-fade to the next
//   libops:previews  the cards' own first clips (ClipStore's queue, "clips" phase make): the slot reads "Making previews
//                    n / total", the line names it and fills to its count
//   libops:single    one item's work (one unsubscribe reaching Steam, operation "unsubscribe"): over within 1.2 s it shows
//                    nothing at all; still running, nothing before 3 s, then "Unsubscribing…" alone (no "0 / 1", no line, the
//                    words spoken), at 900 px too; three items "Unsubscribing 1 / 3" with the line
//   notice:settings  Settings: a running operation's words, a result (the debug bridge) and a real "Clear selected" each say it in
//                    their own row within 1 s; no row of the page moves; the top bar has no status line. libops-notice-settings.png
//   notice:look      a notice rises 4 px as it fades in, sinks as it goes; motion off it only fades; bg-live shadows it
//   notice:browseFail  the backend refuses a download: the item's card shows why (as many lines of it as fit) with Retry, its sidebar the
//                    whole reason with Retry, no error modal; Retry sends the same download again and clears both; Dismiss clears
//                    both; a refused Subscribe (an own copy's) shows the same and its Retry subscribes. libops-browsefail-*.png
//   browse:dlTwice   a selection that holds a card still downloading (the toolbar's Download): one request a card, the running
//                    one's not asked again; its Cancel stops it, the other goes on
//   browse:dlThenApply  a card downloading without being applied, then double-clicked twice: no second request; once it is in it
//                    is applied, once; cancelled it isn't; failed, its Retry downloads and applies. Each ask says "Plays once
//                    it's downloaded: X" in the notice, gone once cancelled or failed; a card downloading to be applied is
//                    applied by its own request alone
//   browse:dlThenApply:base  a preset double-clicked while it downloads and in the library before its base scene: its card is under
//                    way until the base is there, then it is applied, once, a library read older than the base notwithstanding;
//                    the base failed: the card says so with Retry; deleted or cancelled meanwhile: nothing plays, nothing is said
//   browse:dlThenApply:baseRead  the library read while such a preset waits: first listed then, still without its base, it is
//                    applied all the same; listed with its base already, a second double-click adds no second /apply
//   browse:dlThenLink  a card downloading and its link imported from the Library: no request of its own, the card's Cancel ends
//                    both; the link importing first and its card double-clicked: no /download, applied once it is in
//   browse:redownload  a library item Steam left empty, downloaded again from its Browse sidebar: its card's Cancel stops the
//                    request with no error; a double-click meanwhile applies nothing until it is whole, then once.
//                    Each ask says "Plays once it's downloaded: X": the notice on Browse, the line for a click on the Library
//                    card; cancelled, the notice goes
//   notice:browseFailLow  the same on a 16:9 thumbnail's low card: the reason, Retry and the dismiss all clear of the card's title
//                    and of each other, each button the one under the pointer; Retry works. Then on every card size, square and
//                    16:9: the words of a short reason all seen, uncut, clear of the title and the buttons, neither button smaller
//                    than its form's; and so at every card width between, with the longest of what can have failed. libops-browsefail-low.png, libops-browsefail-<shape>-<size>.png (and -light)
//   notice:failOff   motion off: that card's failure fades in and out in place
//   notice:browseGrid  a Browse search that fails says why in the grid, "Try again" asks it again and its cards come
//   notice:browseMore  a next page that fails says so on a strip over the shown cards, which stay; "Try again" asks that page
//   notice:everyTab  what plays stopped (a scene the VRAM guard stops, scenes blocked, the low-VRAM hold), a refused drop and the
//                    loop toggle: on Settings and Browse a notice under the screen carousel's place, inside the window at 1400 and
//                    761 px, moving nothing, with no carousel yet too; on the Library its line alone. A failed download is said on
//                    Settings, on Browse by its card alone. libops-everytab-*.png
//   notice:undo      an Undo the backend refuses says why under the button on Browse, inside the window, moving nothing
//   bar:status:room  the playlist bar's other controls and height stay put whatever the Library's line says
//   bar:status:kept  a result said on Settings is still on the Library's line when that tab is opened within its 5 s, and ends then
//   libops:backfill  the previews made ahead of their cards (Web/PreviewBackfill.cs): six videos imported at once below the fold
//                    of a small window with "Not hovered" on the video: the real line shows "Making previews n / total" and
//                    goes; every card never scrolled into view has its still and its clip; a card scrolled into view mid-run
//                    plays its preview within a few seconds (logged: how long)
//   text:opCount     the slot's "n / total" eases between the backend's steps (components/EaseNumber.tsx roll={false}): a jump
//                    of eight counts through the numbers between, steps of one several a second never roll or fade, never
//                    past either end (motion on: the number trails the line's own count), a long count, up, down and turned to another end
//                    half way, stays at its end once it shows it; motion off it is the line's count in every
//                    frame; motion turned off with a count under way: it stands at its end at once; picture libops-text-opcount.png
// Pictures (looked at, not only counted): libops-appear.png, libops-steady.png, libops-noglow-bglive.png, libops-nomotion.png,
// libops-browse-mid.png, libops-status-*.png, libops-combined*.png, libops-previews.png, libops-single.png in $LIASCAPE_OUT. Exit 1 on any FAIL.
// LIASCAPE_ONLY = a regex over the cell names.
const { app, BrowserWindow } = require("electron");
const { cellGate } = require("./thermal-gate"); // each cell waits while the system SSD is hot (test-ui-matrix.sh). Guard: scripts/test-lock-thermal.sh
const fs = require("fs");
const path = require("path");
const cp = require("child_process");
const MO = require("./motion-off");

const E = process.env;
const U = E.LIASCAPE_URL;
const { withToken, authHeaders } = require("./api-auth"); // the backend's API token (.claude/rules/backend/api.md § Security)
const BS = require("./browse-source"); // the /browse/many shim over this probe's /browse stubs
const OUT = E.LIASCAPE_OUT;
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
app.setPath("userData", path.join(OUT, "electron-user-data"));
// a page replaced under the probe leaves its promises pending: the whole run has a ceiling (.claude/rules/testing.md)
setTimeout(() => { console.log("ERROR probe-libops: overall timeout"); app.exit(2); }, 10 * 60 * 1000).unref();

async function http(method, p, body) {
  try {
    const r = await fetch(U + p, { method, headers: authHeaders({ "Content-Type": "application/json" }), body: body === undefined ? undefined : JSON.stringify(body) });
    let json = null; try { json = await r.json(); } catch { /* empty */ }
    return { status: r.status, json };
  } catch (e) { return { status: 0, json: null, error: e.message }; }
}
// what `pred` answered once it was truthy (false: never within `ms`)
async function waitFor(pred, ms = 8000, step = 100) {
  const end = Date.now() + ms;
  while (Date.now() < end) { try { const r = await pred(); if (r) return r; } catch { /* retry */ } await sleep(step); }
  return false;
}

let win;
// a failed cell's last actions, console, failed requests, screenshot and DOM go to <LIASCAPE_OUT>/failures/<cell>/ (failure-recorder.js)
const rec = require("./failure-recorder").create({ out: process.env.LIASCAPE_OUT });
const js = (code) => win.webContents.executeJavaScript(`(async () => { ${code} })()`);
const shot = async (name) => fs.writeFileSync(path.join(OUT, `libops-${name}.png`), (await win.webContents.capturePage({ x: 0, y: 0, width: 1400, height: 180 })).toPNG());
// the playlist bar's head (the Library's line is in it)
const shotHead = async (name) => { const b = await js(`const r = document.querySelector(".playlist-bar-head").getBoundingClientRect(); return { x: 0, y: Math.max(0, Math.floor(r.top) - 6), width: innerWidth, height: Math.ceil(r.height) + 12 }`);
  fs.writeFileSync(path.join(OUT, `libops-${name}.png`), (await win.webContents.capturePage(b)).toPNG()); };
const J = JSON.stringify;

// three library videos with their full clips at `q`, as on a user's machine before a quality change
async function fixtures(q) {
  const paths = [];
  for (const t of ["libopsA", "libopsB", "libopsC"]) {
    const f = path.join(OUT, `${t}.mp4`);
    if (!fs.existsSync(f)) cp.execFileSync("ffmpeg", ["-nostdin", "-loglevel", "error", "-y", "-f", "lavfi", "-i", "testsrc2=size=1280x720:rate=30",
      "-t", "30", "-c:v", "libx264", "-preset", "ultrafast", "-pix_fmt", "yuv420p", f], { timeout: 60000 });
    const p = (await http("POST", "/library/import", { path: f, title: t })).json?.videoPath;
    if (p) paths.push(p);
  }
  const ask = (p) => http("GET", `/clip?path=${encodeURIComponent(p)}&info=1&w=400&h=400&q=${q}`);
  const done = await waitFor(async () => (await Promise.all(paths.map(ask))).every((r) => r.json?.full && r.json?.q === q), 90000, 600);
  return done ? paths : null;
}
// the background queue at rest: every library video's full clip at the setting's quality with nothing queued for it, and no
// operation listed, on two reads a second apart. An empty GET /library/ops alone isn't rest: one card's clip runs silently,
// and the page's cards may not have asked yet (the stack's own library videos get their first clips from them); a cell that
// starts a sweep then sees that batch's line first. Asking with a tiny box never queues a wider clip.
const VIDEO = /\.(mp4|webm|mkv|mov|m4v|avi)$/i;
const opsIdle = () => {
  let calm = 0;
  return waitFor(async () => {
    const q = (await http("GET", "/settings")).json?.videoPreviewQuality ?? "mid";
    const vids = ((await http("GET", "/library")).json ?? []).filter((i) => !i.isScene && VIDEO.test(i.videoPath ?? ""));
    const rs = await Promise.all(vids.map((i) => http("GET", `/clip?path=${encodeURIComponent(i.videoPath)}&info=1&w=16&h=16&q=${q}`)));
    const rest = rs.every((r) => r.json?.full && !r.json.pending && r.json.q === q) && !((await http("GET", "/library/ops")).json?.ops ?? [1]).length;
    calm = rest ? calm + 1 : 0;
    return calm >= 2;
  }, 180000, 1000);
};
// `debug`: the page with the liascapeDbg bridge (fake operations, a status message), deaf to the backend's own library-ops
// events (FAKE_OPS_ONLY): each of them replaces the page's whole list, so a real operation starting or ending mid-cell
// would wipe the fake ones. The page itself starts real ones whenever its cards ask for clips at a box and quality not made
// yet (after a cell that changed the window, the card size or the quality: libops:backfill, then libops:toggle), and
// opsIdle can't see those before the page is open.
const loadLibrary = async (debug = false, query = "") => {
  await win.loadURL(withToken(U + "/") + (debug ? "&debug&fakeOpsOnly" : "") + query);
  for (let i = 0; i < 100 && !(await js(`return !!document.querySelector(".tab")`)); i++) await sleep(100);
  await js(`[...document.querySelectorAll(".tab")].find((t) => t.textContent.trim() === "Library")?.click(); return true`);
  await sleep(800);
};
// runs before the page's own scripts (every load): on a page opened with `fakeOpsOnly` the events socket drops library-ops
// and GET /library/ops (the page's reads at start and on a reconnect) answers none, so no real operation gets in, and none
// stays drawn after its end event was dropped
const FAKE_OPS_ONLY = `(() => {
  if (!new URLSearchParams(location.search).has("fakeOpsOnly")) return;
  const f = window.fetch.bind(window);
  const noScreens = new URLSearchParams(location.search).has("noScreens"), socks = new Set();
  // an event as the backend would send it, into the page's own socket (notice:everyTab)
  window.__say = (type, payload) => { for (const h of socks) h({ data: JSON.stringify({ type, payload }) }); return socks.size; };
  window.fetch = (u, o = {}) => noScreens && String(u).split("?")[0].endsWith("/screens") ? new Promise(() => {})
    : String(u).split("?")[0].endsWith("/library/ops") && (o.method || "GET").toUpperCase() === "GET"
    ? Promise.resolve(new Response(JSON.stringify({ ops: [] }), { headers: { "Content-Type": "application/json" } })) : f(u, o);
  const W = window.WebSocket;
  window.WebSocket = class extends W {
    set onmessage(f) {
      socks.clear(); if (f) socks.add((m) => f.call(this, m));
      super.onmessage = f && ((m) => { try { const t = JSON.parse(m.data).type; if (t === "library-ops" || (noScreens && t === "screens-changed")) return; } catch { /* not JSON */ } return f.call(this, m); });
    }
    get onmessage() { return super.onmessage; }
  };
})()`;

// the words on the Library's status line (the one coming in, not one fading out)
const WORDS = ".playlist-bar-head .status .st-op:not(.out)";
// every frame until the line has come and gone (≤ ms): the line, its words and its fill as motion-off.js's SAMPLE records them
// ([t, opacity, x, y, w, h] / [t, null]), the texts the words showed, the line's accessible name, whether a tab ever hung
// under the bar, and per frame how far the fill is from its count ([t, px])
// (the frames follow the words' layer through its fade out too: WORDS stops matching it once it is leaving)
const LINE_SAMPLE = (ms) => `(() => new Promise((res) => { const S = { line: ".libops", words: ".playlist-bar-head .status [data-st=op]", fill: ".libops-fill" }, out = { texts: [], aria: [], tab: 0, off: [] };
  for (const k in S) out[k] = [];
  const t0 = performance.now(); let seen = 0, goneAt = 0;
  const f = () => { const t = Math.round(performance.now() - t0);
    for (const k in S) { const e = document.querySelector(S[k]);
      if (!e || !e.getClientRects().length) { out[k].push([t, null]); continue; }
      let op = 1; for (let x = e; x && x.nodeType === 1; x = x.parentElement) op *= +getComputedStyle(x).opacity;
      const r = e.getBoundingClientRect(); out[k].push([t, +op.toFixed(3), +r.x.toFixed(1), +r.y.toFixed(1), +r.width.toFixed(1), +r.height.toFixed(1)]); }
    const l = document.querySelector(".libops");
    if (document.querySelector(".libops-tab")) out.tab++;
    const w = document.querySelector(${JSON.stringify(WORDS)}); if (w && out.texts.at(-1) !== w.textContent) out.texts.push(w.textContent);
    if (l) { seen = 1; goneAt = 0;
      // how far the drawn fill is from the count the line says this frame (a leave runs it out to the end)
      const fl = l.querySelector(".libops-fill"), max = +l.getAttribute("aria-valuemax"), now = +l.getAttribute("aria-valuenow");
      const want = l.classList.contains("closing") && !l.classList.contains("away") ? 1 : max > 0 ? Math.min(1, now / max) : 0;
      if (fl) out.off.push([t, +(fl.getBoundingClientRect().width - want * l.getBoundingClientRect().width).toFixed(1)]);
      const a = [l.getAttribute("role"), l.getAttribute("aria-label"), l.getAttribute("aria-valuetext")].join("|"); if (out.aria.at(-1) !== a) out.aria.push(a); }
    else if (seen && !goneAt) goneAt = t;
    if (t < ${ms} && !(goneAt && t - goneAt > 600)) requestAnimationFrame(f); else res(out); };
  requestAnimationFrame(f); }))()`;
// frames where the fill's drawn width is between its neighbours' (gliding, not stepping)
// the words are right-aligned and hug their text: a count with another digit widens them leftwards; their right edge stays
const rightMoved = (fr) => fr.filter((f, i) => i > 0 && f[1] != null && fr[i - 1][1] != null && Math.abs(f[2] + f[4] - fr[i - 1][2] - fr[i - 1][4]) > 0.75).length;
const gliding = (fr) => fr.filter((f, i) => i > 0 && i < fr.length - 1 && f[1] != null && fr[i - 1][1] != null && fr[i + 1][1] != null
  && f[4] !== fr[i - 1][4] && f[4] !== fr[i + 1][4] && Math.sign(f[4] - fr[i - 1][4]) === Math.sign(fr[i + 1][4] - f[4])).length;
// the shown line's look: the fill's glow, the line's track, the fill of the bar its words sit on and its sweep's animation
const LOOK = `const l = document.querySelector(".libops"); if (!l) return null; const f = l.querySelector(".libops-fill"), w = document.querySelector(${JSON.stringify(WORDS)});
  return { glow: getComputedStyle(f).boxShadow, track: getComputedStyle(l).backgroundColor, bar: w?.closest(".topbar") ? getComputedStyle(w.closest(".topbar")).backgroundColor : null,
    sweep: getComputedStyle(f, "::after").animationName, z: getComputedStyle(l).zIndex, top: l.getBoundingClientRect().top,
    bar: document.querySelector(".topbar").getBoundingClientRect().bottom };`;
// a sweep: change the quality, sample the line until it has come and gone, a picture as it appears and one while it runs
async function sweep(q, pics) {
  await opsIdle();
  const sm = js(`return ${LINE_SAMPLE(60000)}`);
  await http("POST", "/settings", { videoPreviewQuality: q });
  let look = null;
  if (await waitFor(async () => js(`return !!document.querySelector(".libops")`), 20000, 30)) {
    if (pics?.appear) { await sleep(100); await shot(pics.appear); }
    await sleep(500);
    look = await js(LOOK);
    if (pics?.steady) await shot(pics.steady);
  }
  return { sm: await sm, look };
}

// a page opened with `fakeBrowse`: the Workshop's list is six fake items a page, and the backend's answers to a page's own
// download, subscribe, undo and list are what window.__b says ({dl, sub, undo, browse, more}: an error's words, "hold" = no
// answer, null = let it through / succeed); every one asked is recorded in __b.calls. dl "wait": each download and link import
// stays out until __b.go[page's id](answer, status) or its abort (__b.aborted), and an /apply is recorded, never sent on;
// __b.presets: paths the library lists as presets that need their base scene (not those in __b.based), whose wait for it is __b.go["base:" + path]
const FAKE_BROWSE = `(() => {
  if (!new URLSearchParams(location.search).has("fakeBrowse")) return;
  const b = window.__b = { calls: [], dl: null, sub: null, undo: null, browse: null, more: null, own: new URLSearchParams(location.search).get("own"), empty: false,
    go: {}, aborted: [], ...JSON.parse(new URLSearchParams(location.search).get("says") ?? "{}") };
  const wait = (id, signal) => new Promise((ok, no) => { b.go[id] = (x, s = 200) => ok(res(x, s));
    signal?.addEventListener("abort", () => { b.aborted.push(id); no(new DOMException("Aborted", "AbortError")); }); });
  const page = (n) => Array.from({ length: 6 }, (_, i) => ({ title: "fb-" + n + "-" + i, thumbnailUrl: "", animatedThumbnailUrl: null, isScene: false, resolution: "1920 x 1080",
    pageUrl: "https://steamcommunity.com/sharedfiles/filedetails/?id=" + (940000 + n * 10 + i), workshopId: String(940000 + n * 10 + i), addedAt: null, authorName: "probe",
    authorId: "76561190000000007", fileSizeBytes: 1000, subscriptions: 1, favorites: 1, tags: ["Anime"], trailerKnown: true }));
  const f = window.fetch.bind(window);
  const res = (x, s = 200) => Promise.resolve(new Response(JSON.stringify(x), { status: s, headers: { "Content-Type": "application/json" } }));
  const say = (w, ok) => (w === "hold" ? new Promise(() => {}) : w ? res({ error: w }, 500) : res(ok));
  window.fetch = (u, o = {}) => {
    const p = String(u).replace(/^https?:\\/\\/[^/]+/, "").split("?")[0], m = (o.method || "GET").toUpperCase(), body = m === "POST" && o.body ? JSON.parse(o.body) : null;
    if (m !== "POST" && p === "/library" && b.presets) return f(u, o).then(async (r) => { const j = await r.json(); return res([...j, ...b.presets.map((x) => ({ ...j[0], videoPath: x,
      title: x.split("/").pop(), workshopId: x.split("fb-")[1], isScene: true, isPreset: true, presetReason: b.based?.includes(x) ? null : "Needs its base scene", subscribed: false }))]); });
    if (m !== "POST") return p === "/library" && b.own ? f(u, o).then(async (r) => { const j = await r.json(); j[0] = { ...j[0], workshopId: b.own, subscribed: false, ...(b.empty ? { downloadIncomplete: true } : {}) }; return res(j); }) : f(u, o);
    if (p === "/browse" && body.filter) { b.calls.push({ p, body }); return body.page > 1 ? say(b.more, page(body.page)) : say(b.browse, page(1)); }
    if (b.dl === "wait" && p === "/download") { b.calls.push({ p, body }); return wait(body.result.workshopId, o.signal); }
    if (b.dl === "wait" && p === "/library/import-link") { b.calls.push({ p, body }); return wait(body.url.split("?id=")[1], o.signal); }
    if (b.dl === "wait" && p === "/library/redownload") { b.calls.push({ p, body }); return wait("redownload", o.signal); }
    if (b.dl === "wait" && p === "/library/preset-base") { b.calls.push({ p, body }); return b.presets ? wait("base:" + body.path, o.signal) : res({ inLibrary: true, reason: null }); }
    if (b.dl === "wait" && p === "/library/link") return res({ kind: "workshop", id: body.url, title: "fb-link", source: "Steam Workshop", media: "video", inLibrary: false });
    if (b.dl === "wait" && p === "/apply") { b.calls.push({ p, body }); return res({}); }
    if (p === "/download") { b.calls.push({ p, body }); return say(b.dl, {}); }
    if (p === "/workshop/subscribe") { b.calls.push({ p, body }); return say(b.sub, { subscribed: true, inSteamTodo: false, message: "" }); }
    if (p === "/library/undo" && b.undo) return res({ ok: false, count: 0, title: null, message: b.undo });
    return f(u, o);
  };
})()`;
// Browse on the fake Workshop, `says` = what __b answers, from the page's first line (a page opened on Browse asks at once); `own` in the query: the library's first
// item is that Workshop item's own, unsubscribed copy
const browsePage = async (says = {}, query = "") => {
  await win.loadURL("about:blank");
  await win.loadURL(withToken(U + "/") + "&debug&fakeOpsOnly&fakeBrowse&says=" + encodeURIComponent(J(says)) + query);
  for (let i = 0; i < 100 && !(await js(`return !!document.querySelector(".tab") && !!window.liascapeDbg`)); i++) await sleep(100);
  await js(`[...document.querySelectorAll(".tab")].find((t) => t.textContent.trim() === "Browse")?.click(); return true`);
  const ws = ((await http("GET", "/sources")).json ?? []).find((x) => x.supportsTagFilter)?.name;
  await js(`return await ${BS.only(JSON.stringify(ws))}`);
};
const cardOf = (id) => `document.querySelector('[data-morph-id$="?id=${id}"]')`;
const bCalls = (p) => js(`return window.__b.calls.filter((c) => c.p === ${JSON.stringify(p)})`);

const results = [];
const ONLY = require("./cell-filter")(E); // --only, and on a parallel stack its share of the cells (cell-filter.js)
const { listing } = require("./cell-list");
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
  win = new BrowserWindow({ show: true, width: 1400, height: 900, webPreferences: { backgroundThrottling: false } });
  rec.attach(win);
  win.focus();
  try {
    // the debugger needs a renderer: a window that never loaded anything has none
    await win.loadURL("about:blank");
    win.webContents.debugger.attach("1.3");
    await win.webContents.debugger.sendCommand("Page.enable");
    await win.webContents.debugger.sendCommand("Page.addScriptToEvaluateOnNewDocument", { source: FAKE_OPS_ONLY });
    await win.webContents.debugger.sendCommand("Page.addScriptToEvaluateOnNewDocument", { source: BS.SHIM + FAKE_BROWSE });
    await http("POST", "/settings", { settingsLevel: "advanced", previewNotHovered: ["gif", "video", "image"], videoPreviewQuality: "high", glows: true, morphs: true, liveWallpaperBehindAllTabs: false });
    const paths = await fixtures("high");
    await loadLibrary();
    await opsIdle();

    let glowOn = null;
    await cell("libops:motion — fades in, the status slot reads \"Making Low previews n / total\", the fill eases, it fades out", async () => {
      const v = [];
      if (!paths) return ["the fixtures never got their full High clips — proved nothing"];
      const { sm, look } = await sweep("low", { appear: "appear", steady: "steady" });
      glowOn = look;
      fs.writeFileSync(path.join(OUT, "libops-motion.json"), J({ texts: sm.texts, aria: sm.aria, line: MO.brief(sm.line), words: MO.brief(sm.words) }));
      if (!sm.line.some((f) => f[1] != null)) return ["the line never showed — proved nothing"];
      v.push(...MO.judge("the line", sm.line, { appear: true, leave: true, maxMs: 700 }).filter((x) => !/took/.test(x)));
      v.push(...MO.judge("the words", sm.words, { appear: true, leave: true, maxMs: 500, still: false }));
      if (rightMoved(sm.words)) v.push(`the words' right edge moved in ${rightMoved(sm.words)} frames (${MO.brief(sm.words)})`);
      if (sm.tab) v.push(`a tab hung under the top bar in ${sm.tab} frames (the words belong in its status slot)`);
      if (!(gliding(sm.fill) >= 3)) v.push(`the fill didn't ease to its counts (${gliding(sm.fill)} gliding frames)`);
      console.log(`        the fill between its counts (easing) in ${sm.off.filter((f) => Math.abs(f[1]) > 1).length} of ${sm.off.length} frames`);
      const bad = sm.texts.filter((t) => !/^Making Low previews\d+ \/ \d+$/.test(t || ""));
      if (bad.length || !sm.texts.length) v.push(`the status slot read ${J(sm.texts)}, want "Making Low previews" + "n / total"`);
      if (!sm.aria.length || !sm.aria.every((a) => /^progressbar\|Making Low previews\|Making Low previews: \d+ of \d+$/.test(a))) v.push(`its accessible name ${J(sm.aria)}`);
      if (!look) v.push("gone before its look could be read");
      else {
        if (look.glow === "none" || /^rgba?\(0, 0, 0, 0\)/.test(look.glow)) v.push(`glow on: the fill has no glow (${look.glow})`);
        if (look.sweep !== "slide") v.push(`no highlight sweeping along the fill (animation ${look.sweep})`);
        if (Math.abs(look.top - look.bar) > 1) v.push(`not on the top bar's bottom edge (line at ${look.top}, bar ends at ${look.bar})`);
      }
      return v;
    });

    await cell("libops:noGlow — glow off takes the fill's glow; bg-live puts a dark track under it, the words on the bar's fill", async () => {
      const v = [];
      await opsIdle();
      if (!glowOn) { // the glow-on look to compare with, of its own where libops:motion ran on another stack or not at all
        const cur = (await http("GET", "/settings")).json?.videoPreviewQuality;
        glowOn = (await sweep(cur === "low" ? "high" : "low")).look;
      }
      // a POST /settings reaches an open page only through its next read: load it again
      await http("POST", "/settings", { glows: false, liveWallpaperBehindAllTabs: true });
      await loadLibrary();
      const { look } = await sweep("mid", { steady: "noglow-bglive" });
      await http("POST", "/settings", { glows: true, liveWallpaperBehindAllTabs: false });
      await loadLibrary();
      if (!look || !glowOn) return ["the line wasn't up long enough to read its look — proved nothing"];
      if (!(look.glow === "none" || /0px 0px 0px 0px|^rgba?\(0, 0, 0, 0\) 0px 0px 0px$/.test(look.glow))) v.push(`no-glow: the fill still glows (${look.glow})`);
      if (look.track === glowOn.track) v.push(`bg-live: the same track as without the wallpaper behind (${look.track})`);
      if (!look.bar || /rgba?\(0, 0, 0, 0\)|transparent/.test(look.bar)) v.push(`bg-live: the words aren't on the top bar's fill (${look.bar})`);
      return v;
    });

    await cell("libops:noMotion — motion off: the line and its words fade in and out in place, the fill steps, no sweep", async () => {
      const v = [];
      await opsIdle();
      // a sweep to High needs another quality first: the stack starts on High, and on a parallel stack no earlier cell may
      // have moved it
      if ((await http("GET", "/settings")).json?.videoPreviewQuality === "high") await sweep("low");
      await http("POST", "/settings", { morphs: false });
      await loadLibrary();
      const { sm, look } = await sweep("high", { steady: "nomotion" });
      await http("POST", "/settings", { morphs: true });
      await loadLibrary();
      if (!sm.line.some((f) => f[1] != null)) return ["the line never showed — proved nothing"];
      v.push(...MO.judge("motion off, the line", sm.line, { appear: true, leave: true }));
      v.push(...MO.judge("motion off, the words", sm.words, { appear: true, leave: true, still: false }));
      if (rightMoved(sm.words)) v.push(`motion off: the words' right edge moved in ${rightMoved(sm.words)} frames`);
      // a step = the fill on its count in every frame; two counts landing in consecutive frames (the stack's small clips finish
      // fast) look like a glide to a width-only reading, so the fill is judged against the count it shows
      const between = sm.off.filter((f) => Math.abs(f[1]) > 1);
      if (!sm.off.length) v.push("motion off: the fill was never sampled — proved nothing");
      if (between.length) v.push(`motion off: the fill sat between its counts in ${between.length} frames (want steps; [t, px off]: ${J(between.slice(0, 4))})`);
      console.log(`        motion off: the fill off its count in ${between.length} of ${sm.off.length} frames; width changes in consecutive frames: ${gliding(sm.fill)}`);
      if (look && look.sweep !== "none") v.push(`motion off: the highlight still sweeps (${look.sweep})`);
      if (!sm.texts.every((t) => /^Making High previews\d+ \/ \d+$/.test(t || ""))) v.push(`the status slot read ${J(sm.texts)}`);
      return v;
    });

    await cell("libops:hold — on Settings a quality change waits; switching to the Library starts it", async () => {
      await opsIdle();
      const tabTo = (t) => js(`const b = [...document.querySelectorAll(".tab")].find((x) => x.textContent.trim() === ${J(t)}); b?.click(); return !!b`);
      if (!(await tabTo("Settings"))) return ["no Settings tab"];
      await sleep(800);
      const cur = (await http("GET", "/settings")).json?.videoPreviewQuality;
      const q = cur === "mid" ? "low" : "mid";
      await http("POST", "/settings", { videoPreviewQuality: q });
      await sleep(7000);   // the settle is 4 s
      const v = [];
      const held = ((await http("GET", "/library/ops")).json?.ops ?? []).some((o) => o.id === "clips");
      if (held) v.push(`on Settings: the sweep to ${q} started anyway`);
      if (await js(`return !!document.querySelector(".libops")`)) v.push("on Settings: the line showed");
      await tabTo("Library");
      const t0 = Date.now();
      const shown = await waitFor(async () => js(`return !!document.querySelector(".libops")`), 8000, 50);
      if (!shown) v.push("back on the Library: no sweep line within 8 s");
      else console.log(`        the line showed ${Date.now() - t0} ms after leaving Settings`);
      await opsIdle();
      return v;
    });

    await cell("libops:resync — a page opened mid-operation shows the line at once", async () => {
      await opsIdle();
      // another quality than the current one (whatever the cells before it on this stack left), so a sweep runs
      const q = (await http("GET", "/settings")).json?.videoPreviewQuality === "low" ? "high" : "low";
      await http("POST", "/settings", { videoPreviewQuality: q });
      const running = await waitFor(async () => ((await http("GET", "/library/ops")).json?.ops ?? []).some((o) => o.id === "clips" && o.phase === q), 20000, 100);
      if (!running) return ["no sweep ran — proved nothing"];
      await win.loadURL(withToken(U + "/"));
      const t0 = Date.now();
      const shown = await waitFor(async () => js(`return !!document.querySelector(".libops")`), 5000, 50);
      const still = ((await http("GET", "/library/ops")).json?.ops ?? []).some((o) => o.id === "clips" && o.phase === q);
      if (!shown && still) return [`the reloaded page didn't show the running sweep within 5 s`];
      if (!shown) return ["the sweep ended before the page loaded — proved nothing"];
      return Date.now() - t0 > 4000 ? [`the line took ${Date.now() - t0} ms to show on the reloaded page`] : [];
    });

    const tabTo = async (t) => { await js(`const b = [...document.querySelectorAll(".tab")].find((x) => x.textContent.trim() === ${J(t)}); b?.click(); return !!b`); await sleep(700); };
    const opsRunning = async () => ((await http("GET", "/library/ops")).json?.ops ?? []).length > 0;

    await cell("libops:browse — on Browse the line fades out where it is and neither it nor its words show; back on the Library they do", async () => {
      // an operation that holds still (the debug bridge's, as the library-ops event sets it): a real sweep here ends in seconds
      const v = [];
      await opsIdle();
      await loadLibrary(true);
      if (!(await js(`return typeof window.liascapeDbg?.ops === "function"`))) return ["no debug bridge (liascapeDbg.ops) — proved nothing"];
      await js(`window.liascapeDbg.ops([{ id: "clips", phase: "low", done: 5, total: 12 }]); return true`);
      if (!(await waitFor(async () => js(`return !!document.querySelector(".libops")`), 3000, 30))) return ["no line showed — proved nothing"];
      await sleep(900);
      const sm = js(`return ${MO.SAMPLE({ line: ".libops", fill: ".libops-fill" }, 700)}`);
      await sleep(60);
      await js(`[...document.querySelectorAll(".tab")].find((x) => x.textContent.trim() === "Browse").click(); return true`);
      await sleep(70); await shot("browse-mid");
      const fr = await sm;
      await sleep(600);
      const onBrowse = await js(`return { line: !!document.querySelector(".libops"), words: !!document.querySelector(".playlist-bar-head .status [data-st=op]")?.getClientRects().length }`);
      // still: false — Browse's bar is a little shorter, and the line stays on its edge as it fades
      v.push(...MO.judge("leaving for Browse, the line", fr.line, { leave: true, still: false }).filter((x) => !/took/.test(x)));
      const ws = fr.fill.filter((f) => f[1] != null).map((f) => f[4]);
      if (ws.length > 1 && Math.max(...ws) - Math.min(...ws) > 1) v.push(`leaving for Browse the fill moved (${Math.min(...ws)} → ${Math.max(...ws)} px wide): it fades where it is`);
      if (onBrowse.line || onBrowse.words) v.push(`on Browse while it runs: line ${onBrowse.line}, words ${onBrowse.words} (want neither)`);
      const sm2 = js(`return ${MO.SAMPLE({ line: ".libops", words: ".playlist-bar-head .status [data-st=op]" }, 1300)}`);
      await sleep(60);
      await js(`[...document.querySelectorAll(".tab")].find((x) => x.textContent.trim() === "Library").click(); return true`);
      const fr2 = await sm2;
      v.push(...MO.judge("back on the Library, the line", fr2.line, { appear: true, still: false }).filter((x) => !/took/.test(x)));
      v.push(...MO.judge("back on the Library, the words", fr2.words, { appear: true }).filter((x) => !/took/.test(x)));
      await js(`window.liascapeDbg.ops([]); return true`); await sleep(800);
      return v;
    });

    // the slot's words and their layers: what it says, the classes of the layers in it, the playlist bar head's other controls
    const SLOT = `const st = document.querySelector(".playlist-bar-head .status"); const live = st.querySelector(".st-layer:not(.out)");
      const wrap = st.querySelector(".st-wrap");
      return { kind: st.dataset.status, text: live?.textContent ?? null, title: live?.getAttribute("title") ?? null,
        toggle: wrap?.getAttribute("role") === "button", name: wrap?.getAttribute("aria-label") ?? null, dot: st.querySelector(".st-dots")?.dataset.on ?? null,
        right: [...document.querySelectorAll(".playlist-bar-head > :not(.pl-tip-slot)")].map((e) => { const b = e.getBoundingClientRect(); return [Math.round(b.x * 2) / 2, Math.round(b.width * 2) / 2]; }),
        line: document.querySelector(".libops")?.getAttribute("aria-label") ?? null };`;
    const slot = () => js(SLOT);
    const dbg = (call) => js(`return window.liascapeDbg.${call}`);
    const LAYERS = { hint: ".playlist-bar-head .status [data-st=hint]", op: ".playlist-bar-head .status [data-st=op]", status: ".playlist-bar-head .status [data-st=status]",
      playing: ".playlist-bar-head .status [data-st=playing]" };
    // a change of what the slot says: the one leaving fades out while the one coming fades in, neither moves
    const xfade = async (what, from, to, act) => {
      const sm = js(`return ${MO.SAMPLE(LAYERS, 900)}`);
      await sleep(60); await act();
      const fr = await sm;
      return [...MO.judge(`${what}: the ${from} leaving`, fr[from], { leave: true, maxMs: 400 }), ...MO.judge(`${what}: the ${to} coming`, fr[to], { appear: true, maxMs: 400 })];
    };

    await cell("libops:status — a status message, else the operation's words, else the hint; each change cross-fades, nothing beside it moves", async () => {
      const v = [];
      await opsIdle();
      await loadLibrary(true);
      if (!(await js(`return typeof window.liascapeDbg?.ops === "function"`))) return ["no debug bridge (liascapeDbg.ops) — proved nothing"];
      await dbg(`status("")`); await dbg(`ops([])`); await sleep(400);
      let r = await slot();
      if (r.kind !== "hint" || r.text !== "Your downloaded wallpapers") v.push(`no operation, no message: the slot reads ${r.kind} "${r.text}" (want the hint)`);
      const right0 = J(r.right);
      v.push(...await xfade("the operation starting", "hint", "op", () => dbg(`ops([{ id: "clips", phase: "low", done: 1, total: 6 }])`)));
      r = await slot();
      if (r.kind !== "op" || r.text !== "Making Low previews1 / 6") v.push(`an operation running: the slot reads ${r.kind} "${r.text}"`);
      if (r.toggle) v.push("nothing playing (one thing to tell), yet the words are a toggle");
      if (J(r.right) !== right0) v.push(`the words came and the bar head's other controls moved: ${right0} → ${J(r.right)}`);
      await shotHead("status-op");
      v.push(...await xfade("a status message", "op", "status", () => dbg(`status("Applied: probe wallpaper")`)));
      r = await slot();
      if (r.kind !== "status" || r.text !== "Applied: probe wallpaper") v.push(`a message over the operation: the slot reads ${r.kind} "${r.text}"`);
      if (J(r.right) !== right0) v.push(`the message moved the bar head's other controls: ${J(r.right)}`);
      await shotHead("status-message");
      v.push(...await xfade("the message cleared", "status", "op", () => dbg(`status("")`)));
      // the change held half-way, motion on and off, for the eye
      for (const m of ["on", "off"]) {
        await js(`document.documentElement.classList.toggle("no-motion", ${m === "off"}); return true`);
        await dbg(`status("Half-way: a message, motion ${m}")`);
        const held = await waitFor(() => js(`const a = [...document.querySelectorAll(".playlist-bar-head .st-layer")].flatMap((e) => e.getAnimations()); if (a.length < 2) return 0;
          for (const x of a) { x.pause(); x.currentTime = x.effect.getComputedTiming().duration / 2; } return a.length`), 1000, 5);
        if (!held) v.push(`motion ${m}: no two layers fading at once — the half-way picture proved nothing`);
        await sleep(80); await shotHead(`status-fade-${m}`);
        await js(`for (const e of document.querySelectorAll(".playlist-bar-head .st-layer")) for (const a of e.getAnimations()) a.play(); return true`);
        await sleep(400); await dbg(`status("")`); await sleep(400);
      }
      await js(`document.documentElement.classList.remove("no-motion"); return true`);
      r = await slot();
      if (r.kind !== "op") v.push(`the message cleared: the slot reads ${r.kind} "${r.text}" (want the operation again)`);
      win.setContentSize(900, 900); await sleep(600);
      r = await slot();
      if (r.text !== "1 / 6" || !/Making Low previews: 1 of 6/.test(r.title ?? "")) v.push(`900 px: the slot reads "${r.text}", tooltip "${r.title}" (want "1 / 6", the full wording in the tooltip)`);
      await shotHead("status-narrow");
      win.setContentSize(1400, 900); await sleep(600);
      // Settings has no status line: the words sit beside the row that started the work ("Video preview quality")
      await tabTo("Settings");
      r = await slot();
      const note = await js(`const n = document.querySelector("[data-notice='op:clips']"); return n && n.getClientRects().length ? n.textContent : null`);
      if (!/^Making Low previews 1 \/ 6$/.test(note ?? "") || !r.line) v.push(`on Settings: the row's notice reads ${J(note)}, the line ${r.line} (want both)`);
      if (await js(`return !!document.querySelector(".topbar .status")`)) v.push("on Settings: a status slot in the top bar");
      await tabTo("Browse");
      await sleep(400);
      r = await slot();
      if (r.line || await js(`return !!document.querySelector("[data-notice]")?.getClientRects().length`)) v.push(`on Browse: the line ${r.line} or a notice shows (want neither)`);
      await tabTo("Library");
      v.push(...await xfade("the operation ending", "op", "hint", () => dbg(`ops([])`)));
      return v;
    });

    await cell("libops:combined — three operations: one line (summed), the first one named with \"· +2 more\", no switching while counts move, the next named when it ends", async () => {
      const v = [];
      await opsIdle();
      await loadLibrary(true);
      if (!(await js(`return typeof window.liascapeDbg?.ops === "function"`))) return ["no debug bridge (liascapeDbg.ops) — proved nothing"];
      await dbg(`status("")`);
      const set = (ops) => dbg(`ops(${J(ops)})`);
      const C = (d) => ({ id: "clips", phase: "low", done: d, total: 12 }), Sc = (d) => ({ id: "scene-loudness", phase: "", done: d, total: 4 }), Vi = (d) => ({ id: "video-loudness", phase: "", done: d, total: 8 });
      await set([C(3)]); await sleep(120);
      await set([C(3), Sc(1)]); await sleep(120);
      await set([C(3), Sc(1), Vi(0)]); await sleep(1300);
      const LINE = `const l = document.querySelector(".libops"); if (!l) return null; const m = new DOMMatrixReadOnly(getComputedStyle(l.querySelector(".libops-fill")).transform);
        return { label: l.getAttribute("aria-label"), text: l.getAttribute("aria-valuetext"), now: +l.getAttribute("aria-valuenow"), max: +l.getAttribute("aria-valuemax"), scale: +m.a.toFixed(3) };`;
      let l = await js(LINE), r = await slot();
      console.log(`        three at once: ${J({ l, r })}`);
      if (!l) return [...v, "no line with three operations running"];
      if (r.text !== "Making Low previews3 / 12· +2 more") v.push(`the slot reads "${r.text}" (want "Making Low previews" "3 / 12" "· +2 more")`);
      if (l.label !== "Making Low previews, Measuring scene loudness, Measuring video loudness") v.push(`the line's name is "${l.label}" (want all three)`);
      if (l.text !== "Making Low previews: 3 of 12, Measuring scene loudness: 1 of 4, Measuring video loudness: 0 of 8") v.push(`the line's value text is "${l.text}"`);
      if (l.now !== 4 || l.max !== 24 || Math.abs(l.scale - 4 / 24) > 0.01) v.push(`the fill is ${l.scale} (${l.now} / ${l.max}), want the sum: 4 / 24`);
      await shot("combined");
      // counts moving: the named one stays (never a cycle)
      const sm = js(`return new Promise((res) => { const seen = new Set(); const t0 = performance.now(); const f = () => { const w = document.querySelector(${J(WORDS)}); if (w) seen.add(w.dataset.opId);
        if (performance.now() - t0 < 1500) requestAnimationFrame(f); else res([...seen]); }; requestAnimationFrame(f); })`);
      for (const [c, sc, vi] of [[4, 2, 1], [4, 3, 3], [5, 4, 5], [6, 4, 6]]) { await set([C(c), Sc(sc), Vi(vi)]); await sleep(300); }
      const named = await sm;
      if (named.length !== 1 || named[0] !== "clips") v.push(`while the counts moved the words named ${J(named)} (want clips alone)`);
      win.setContentSize(900, 900); await sleep(600);
      r = await slot();
      if (r.text !== "6 / 12+2" || !/Measuring video loudness: 6 of 8/.test(r.title ?? "")) v.push(`900 px: the slot reads "${r.text}", tooltip "${r.title}" (want "6 / 12" "+2", every operation in the tooltip)`);
      await shot("combined-narrow");
      win.setContentSize(1400, 900); await sleep(600);
      // the named one ends: the words cross-fade to the next
      const sm2 = js(`return ${MO.SAMPLE({ old: ".playlist-bar-head .status [data-op-id=clips]", next: ".playlist-bar-head .status [data-op-id=scene-loudness]" }, 900)}`);
      await sleep(60); await set([Sc(4), Vi(6)]);
      const fr = await sm2;
      v.push(...MO.judge("the named one ending: its words", fr.old, { leave: true, maxMs: 400 }), ...MO.judge("the next one's words", fr.next, { appear: true, maxMs: 400 }));
      r = await slot(); l = await js(LINE);
      if (r.text !== "Measuring scene loudness4 / 4· +1 more") v.push(`after the first ended the slot reads "${r.text}" (want "Measuring scene loudness" "4 / 4" "· +1 more")`);
      if (!l || l.now !== 10 || l.max !== 12) v.push(`after the first ended the line sums ${l?.now} / ${l?.max} (want 10 / 12)`);
      await set([]); await sleep(900);
      r = await slot();
      if (r.kind !== "hint" || r.line) v.push(`all ended: the slot reads ${r.kind}, the line ${r.line} (want the hint, no line)`);
      return v;
    });

    await cell("text:opCount — the slot's count eases between the backend's steps and never rolls; motion off it shows its end", async () => {
      const v = [];
      const reduced = (on) => win.webContents.debugger.sendCommand("Emulation.setEmulatedMedia", { features: [{ name: "prefers-reduced-motion", value: on ? "reduce" : "" }] });
      try {
        for (const motion of [true, false]) {
          await http("POST", "/settings", { morphs: motion });
          await opsIdle();
          await loadLibrary(true);
          if (!(await js(`return typeof window.liascapeDbg?.ops === "function"`))) return ["no debug bridge (liascapeDbg.ops) — proved nothing"];
          if ((await js(`return document.documentElement.classList.contains("no-motion")`)) === motion) return [":root.no-motion doesn't follow the setting — proved nothing"];
          await dbg(`status("")`);
          const N = ".playlist-bar-head .status .st-layer:not(.out) .st-op-n", m = motion ? "on" : "off";
          const set = (done) => dbg(`ops(${J([{ id: "clips", phase: "low", done, total: 12 }])})`);
          const done = (t) => t.split("/")[0];
          // per frame: the number shown, the backend's own count (the line's value, drawn in the same commit), the OS's reduced motion
          const beside = (ms) => js(`return new Promise((res) => { const out = [], t0 = performance.now(); const f = () => {
            const n = document.querySelector(${J(N)}), l = document.querySelector(".libops");
            if (n && l) out.push([parseInt(n.textContent, 10), +l.getAttribute("aria-valuenow"), matchMedia("(prefers-reduced-motion: reduce)").matches]);
            if (performance.now() - t0 < ${ms}) requestAnimationFrame(f); else res(out); }; requestAnimationFrame(f); })`);
          await set(1);
          if (!(await waitFor(async () => (await js(`return document.querySelector(${J(N)})?.textContent ?? null`)) === "1 / 12", 3000))) return [...v, `motion ${m}: the slot never read "1 / 12" (${J(await slot())}) — proved nothing`];
          await sleep(700);
          const jump = js(`return await ${MO.SWAP_SAMPLE(N, 1100)}`);
          await sleep(150); await set(9);
          if (motion) { await sleep(110); await shot("text-opcount", ".playlist-bar-head"); }
          const fr = await jump;
          v.push(...MO.judgeEase(`motion ${m}: 1 → 9`, fr, 1, 9, { motion, num: done }));
          console.log(`        ${m} jump: ${fr.map((x) => x[1]).filter((x, i, a) => x !== a[i - 1]).join(" > ")}`);
          // steps of one, several a second: carried on as one ease, never a roll per step
          await sleep(500);
          const run = js(`return await ${MO.SWAP_SAMPLE(N, 1300)}`), pair = beside(1300);
          await sleep(100);
          for (const d of [10, 11, 12]) { await set(d); await sleep(90); }
          const fr2 = await run, pr = await pair, late = pr.filter(([n, asked]) => n !== asked);
          console.log(`        ${m} steps: ${late.length} of ${pr.length} frames show another number than the line's`);
          if (![9, 10, 11, 12].every((d) => pr.some((x) => x[1] === d))) v.push(`motion ${m}: the line didn't go 9 → 12 by ones (${J([...new Set(pr.map((x) => x[1]))])}) — proved nothing`);
          else if (motion && late.length < 2) v.push(`motion on: the steps showed at once (${late.length} frames behind the line's count), want them eased`);
          else if (!motion && late.length) v.push(`motion off: the number trailed the line's count in ${late.length} frames (${J(late[0].slice(0, 2))}), want each step at once`);
          v.push(...MO.judgeEase(`motion ${m}: 9 → 12 a step every 90 ms`, fr2, 9, 12, { motion: false, num: done }).filter((x) => !/with motion off/.test(x)));
          if (!fr2.some((x) => x[1] != null && done(x[1]).trim() === "12")) v.push(`motion ${m}: the steps never reached 12`);
          const far = (n) => dbg(`ops(${J([{ id: "clips", phase: "low", done: n, total: 1000 }])})`);
          // a long count (the spring's swing back under its end is under 1 % of it) never leaves its end again
          if (motion) {
            for (const [what, start, end, turn] of [["1 → 900", 1, 900], ["900 → 1", 900, 1], ["1 → 900, turned to 300 on its way", 1, 900, 300]]) {
              const last = turn ?? end;
              // a busy machine can draw too few frames of a count, or finish it before the turn is asked: tried again
              for (let i = 1; ; i++) {
                await far(start); await sleep(900);
                const at = beside(1100);
                await sleep(100); await far(end);
                // the turn is asked in the page, on the first frame that shows the count past it, with the number shown then
                const shown = turn == null ? null : await js(`return new Promise((res) => { const t0 = performance.now(); const f = () => {
                  const n = parseInt(document.querySelector(${J(N)})?.textContent ?? "", 10);
                  if (n > ${turn} || performance.now() - t0 > 700) { window.liascapeDbg.ops(${J([{ id: "clips", phase: "low", done: turn, total: 1000 }])}); res(n); }
                  else requestAnimationFrame(f); }; f(); })`);
                // from the frame the last end was asked for: a count turned round may pass that number on its way out
                const fr = await at, seen = fr.slice(fr.findIndex((x) => x[1] === last)).map((x) => x[0]), k = seen.indexOf(last);
                const run = seen.filter((n, j) => n !== seen[j - 1]);
                console.log(`        ${what}: ${run.join(" > ")}${turn == null ? "" : ` (${shown} shown when ${turn} was asked)`}`);
                const why = turn != null && !(shown > turn && shown < end) ? `${shown} shown when ${turn} was asked, not a count under way`
                  : run.length < 4 || k < 0 ? `${run.join(" > ")}, never a count to ${last}` : null;
                if (why && i < 5) continue;
                if (why) v.push(`${what}: ${why}, ${i} times — proved nothing`);
                else if (seen.slice(k).some((n) => n !== last)) v.push(`${what}: reached ${last}, then read ${J([...new Set(seen.slice(k))])}`);
                break;
              }
            }
          }
          // motion turned off with a count under way, its end unchanged (the OS's switch: it reaches the page within a frame)
          // a long count, so any frame of it tells a stop from the count's own finish; tried again when the switch came too late
          for (let i = 0, hit = false; motion && !hit; i++) {
            if (i === 5) { v.push("motion turned off mid-count: never caught a count under way — proved nothing"); break; }
            await far(1); await sleep(900);
            const flip = beside(900);
            await sleep(100); await far(900);
            // the switch goes out on the first frame that shows the count under way; the number is read here, as `beside`'s frame
            // callback runs before the count's own and sees that frame's old one
            const at = await js(`return new Promise((res) => { const t0 = performance.now(); const f = () => {
              const n = parseInt(document.querySelector(${J(N)})?.textContent ?? "", 10);
              if (n > 1 || performance.now() - t0 > 700) res(n); else requestAnimationFrame(f); }; f(); })`);
            await reduced(true);
            const fl = await flip; await reduced(false);
            const k = fl.findIndex((x) => x[2]), last = k > 0 ? Math.max(at, fl[k - 1][0]) : null;
            hit = k > 0 && last > 1 && last < 800;
            if (!hit) { console.log(`        the switch came at ${last}: again`); continue; }
            const after = fl.slice(k + 1).map((x) => x[0]); // the frame of the switch itself may still be the old one
            console.log(`        motion turned off at ${last}: ${[...new Set(after)].join(" > ")}`);
            if (!after.length || after.some((n) => n !== 900)) v.push(`motion turned off at ${last} of 1 → 900: then it read ${J([...new Set(after)])}, want 900 at once`);
          }
          await set(12); await dbg(`ops([])`); await sleep(600);
        }
        return v;
      } finally { await reduced(false).catch(() => {}); await dbg(`ops([])`).catch(() => {}); await http("POST", "/settings", { morphs: true }); }
    });

    await cell("libops:previews — the cards' own first clips: \"Making previews n / total\" in the slot, the line named and filled", async () => {
      const v = [];
      await opsIdle();
      await loadLibrary(true);
      if (!(await js(`return typeof window.liascapeDbg?.ops === "function"`))) return ["no debug bridge (liascapeDbg.ops) — proved nothing"];
      await dbg(`status("")`);
      // API: the backend's op for the cards' own first clips (Web/ClipStore.cs ReportLocked): id clips, phase make
      await dbg(`ops([{ id: "clips", phase: "make", done: 3, total: 16 }])`); await sleep(1300);
      const l = await js(`const l = document.querySelector(".libops"); if (!l) return null; const m = new DOMMatrixReadOnly(getComputedStyle(l.querySelector(".libops-fill")).transform);
        return { label: l.getAttribute("aria-label"), text: l.getAttribute("aria-valuetext"), scale: +m.a.toFixed(3) };`);
      const r = await slot();
      console.log(`        previews: ${J({ l, r })}`);
      if (!l) return ["no line for the previews operation"];
      if (r.kind !== "op" || r.text !== "Making previews3 / 16") v.push(`the slot reads ${r.kind} "${r.text}" (want "Making previews" "3 / 16")`);
      if (l.label !== "Making previews" || l.text !== "Making previews: 3 of 16") v.push(`the line's name "${l.label}", value text "${l.text}"`);
      if (Math.abs(l.scale - 3 / 16) > 0.01) v.push(`the fill is ${l.scale}, want ${(3 / 16).toFixed(3)}`);
      await shot("previews");
      await dbg(`ops([])`); await sleep(900);
      return v;
    });

    // one item's work (an unsubscribe of one wallpaper reaching Steam): a quick one shows nothing at all, a long one only its
    // words ("Unsubscribing…", no "0 / 1", no line) from 3 s on; two or more items show the count and the line as usual
    await cell("libops:single — one item's quick work shows nothing, a long one its words alone (no count, no line); two items the count and the line", async () => {
      const v = [];
      await opsIdle();
      await loadLibrary(true);
      if (!(await js(`return typeof window.liascapeDbg?.ops === "function"`))) return ["no debug bridge (liascapeDbg.ops) — proved nothing"];
      await dbg(`status("")`);
      const seen = () => js(`return { op: !!document.querySelector(".playlist-bar-head .status [data-st=op]"), line: !!document.querySelector(".libops") }`);
      // API: SteamOps.StartDrain's operation: id unsubscribe, phase steam
      const U1 = (d) => ({ id: "unsubscribe", phase: "steam", done: d, total: 1 });
      // quick: over in 1.2 s, sampled every 100 ms to past its end
      await dbg(`ops(${J([U1(0)])})`);
      let shown = 0;
      for (let t = 0; t < 20; t++) { const s = await seen(); if (s.op || s.line) shown++; if (t === 12) await dbg(`ops([])`); await sleep(100); }
      if (shown) v.push(`a quick single unsubscribe showed in the top bar (${shown} of 20 samples had the words or the line)`);
      // long: nothing before 3 s, then the words alone
      await dbg(`ops(${J([U1(0)])})`);
      let early = 0;
      for (let t = 0; t < 24; t++) { const s = await seen(); if (s.op || s.line) early++; await sleep(100); }
      if (early) v.push(`a single unsubscribe showed before 3 s (${early} of 24 samples)`);
      if (!(await waitFor(async () => (await seen()).op, 2500))) v.push("a single unsubscribe still running past 3 s never showed its words");
      await sleep(400);
      const one = await js(`const op = document.querySelector(".playlist-bar-head .status [data-st=op]:not(.out)");
        return op && { text: op.textContent, n: !!op.querySelector(".st-op-n"), hidden: op.getAttribute("aria-hidden"), id: op.dataset.opId, line: !!document.querySelector(".libops") }`);
      console.log(`        single: ${J(one)}`);
      if (!one || one.text !== "Unsubscribing…" || one.n || one.id !== "unsubscribe") v.push(`the long single unsubscribe reads ${J(one)} (want "Unsubscribing…", no count)`);
      if (one?.line) v.push("the long single unsubscribe has a progress line");
      if (one && one.hidden === "true") v.push("with no line to speak for it, the slot's words are aria-hidden");
      await shot("single");
      // the same at 900 px (narrow: a count would show alone; one item shows its words)
      const size = win.getSize();
      win.setSize(900, size[1]); await sleep(600);
      const narrow = await js(`return document.querySelector(".playlist-bar-head .status [data-st=op]:not(.out)")?.textContent ?? null`);
      win.setSize(size[0], size[1]); await sleep(400);
      if (narrow !== "Unsubscribing…") v.push(`900 px: the single unsubscribe reads ${J(narrow)} (want "Unsubscribing…")`);
      // two items: the count and the line
      await dbg(`ops(${J([{ id: "unsubscribe", phase: "steam", done: 1, total: 3 }])})`); await sleep(900);
      const many = await js(`const op = document.querySelector(".playlist-bar-head .status [data-st=op]:not(.out)"); const l = document.querySelector(".libops");
        return { text: op?.textContent ?? null, line: l?.getAttribute("aria-label") ?? null, value: l?.getAttribute("aria-valuetext") ?? null }`);
      console.log(`        three: ${J(many)}`);
      if (many.text !== "Unsubscribing1 / 3" || many.line !== "Unsubscribing" || many.value !== "Unsubscribing: 1 of 3") v.push(`three unsubscribes read ${J(many)} (want "Unsubscribing" "1 / 3" and the line)`);
      await dbg(`ops([])`); await sleep(900);
      return v;
    });

    // the previews made ahead of their cards: six new videos land below the fold at once; with "Not hovered" on the video each
    // needs its still and its clip (seconds each, so the line has time to show). Nothing scrolls to them but one card, scrolled
    // into view mid-run: its preview must not wait behind the queue.
    await cell("libops:backfill — cards never scrolled into view get their still and clip in the background; the line shows \"Making previews\" and goes; a card scrolled in mid-run plays promptly", async () => {
      const v = [];
      await opsIdle();
      const size = win.getSize();
      let cardSize = "Medium";
      try {
        win.setSize(900, 560); await sleep(400);
        // Large cards: few columns, so the six span two rows and one row can stay out of view
        cardSize = (await http("GET", "/settings")).json?.cardSize ?? "Medium";
        await http("POST", "/settings", { previewNotHovered: ["video", "gif", "image"], videoPreviewQuality: "low", cardSize: "Large" });
        await loadLibrary();
        await opsIdle();
        // fillers first (short, small: their own previews are quick): the Library lists the newest last, so the six land below
        // the fold of this window
        const fill = [];
        for (let i = 0; i < 16; i++) {
          const f = path.join(OUT, `bfFill${i}.mp4`);
          if (!fs.existsSync(f)) cp.execFileSync("ffmpeg", ["-nostdin", "-loglevel", "error", "-y", "-f", "lavfi", "-i", `testsrc2=size=320x180:rate=10`,
            "-t", "2", "-c:v", "libx264", "-preset", "ultrafast", "-pix_fmt", "yuv420p", f], { timeout: 60000 });
          const r = await http("POST", "/library/import", { path: f, title: `bfFill${i}` });
          if (r.json?.videoPath) fill.push(r.json.videoPath);
        }
        await opsIdle();
        await js(`document.querySelector(".lib-scroll").scrollTop = 0; return true`);
        const files = [];
        for (const t of ["bfA", "bfB", "bfC", "bfD", "bfE", "bfF"]) {
          const f = path.join(OUT, `${t}.mp4`);
          if (!fs.existsSync(f)) cp.execFileSync("ffmpeg", ["-nostdin", "-loglevel", "error", "-y", "-f", "lavfi", "-i", "testsrc2=size=1280x720:rate=30",
            "-t", "60", "-c:v", "libx264", "-preset", "ultrafast", "-pix_fmt", "yuv420p", f], { timeout: 60000 });
          files.push([t, f]);
        }
        const sm = js(`return ${LINE_SAMPLE(150000)}`);
        // at once: one plan for all six (an import plans again; plans coalesce)
        const paths = (await Promise.all(files.map(([t, f]) => http("POST", "/library/import", { path: f, title: t })))).map((r) => r.json?.videoPath).filter(Boolean);
        if (paths.length !== 6) return [`imported ${paths.length} of 6 — proved nothing`];
        // which new cards the viewport shows (never: the backfill's own work)
        // (inside the grid's scroll box and the window both)
        const onScreen = () => js(`const sc = document.querySelector(".lib-scroll").getBoundingClientRect(), top = Math.max(0, sc.top), bottom = Math.min(innerHeight, sc.bottom);
          return ${J(paths)}.filter((p) => { const c = document.querySelector('.thumb-wrap[data-morph-id="lib-' + CSS.escape(p) + '"]'); if (!c) return false;
            const r = c.getBoundingClientRect(); return r.bottom > top && r.top < bottom && r.width > 0; })`);
        const seen = new Set();
        await waitFor(async () => (await js(`return document.querySelectorAll(".card.lib").length`)) > 0, 5000);
        await sleep(600);
        for (const p of await onScreen()) seen.add(p);
        console.log(`        the grid: ${J(await js(`const sc = document.querySelector(".lib-scroll"), r = sc.getBoundingClientRect(), c = document.querySelectorAll(".card.lib");
          return { cards: c.length, scroll: [Math.round(r.top), Math.round(r.bottom), sc.scrollHeight, sc.clientHeight], win: [innerWidth, innerHeight], last: Math.round(c[c.length - 1]?.getBoundingClientRect().top) }`))}`);
        // mid-run: the grid scrolled down until all but the six's last row show; the last card that comes into view must play
        // its preview (its clip) promptly, and the last row stays out of view
        let promptMs = null;
        if (await waitFor(async () => js(`return !!document.querySelector(".libops")`), 30000, 50)) {
          await sleep(800);
          const rows = await js(`const sc = document.querySelector(".lib-scroll"), top0 = sc.getBoundingClientRect().top - sc.scrollTop;
            return ${J(paths)}.map((p) => Math.round(document.querySelector('.thumb-wrap[data-morph-id="lib-' + CSS.escape(p) + '"]').getBoundingClientRect().top - top0))`);
          const lastRow = Math.max(...rows);
          const last = paths.filter((p, i) => rows[i] < lastRow).at(-1);
          if (!last) return [...v, `the six share one row (${J(rows)}): none can stay out of view — proved nothing`];
          const t0 = Date.now();
          await js(`const sc = document.querySelector(".lib-scroll"); sc.scrollTo({ top: ${lastRow} - sc.clientHeight - 2, behavior: "instant" }); return true`);
          await sleep(100);
          for (const p of await onScreen()) seen.add(p);
          const played = await waitFor(async () => js(`const c = document.querySelector('.thumb-wrap[data-morph-id="lib-' + CSS.escape(${J(last)}) + '"]');
            const i = c?.querySelector("img.thumb"), vd = c?.querySelector("video"); return !!(i && i.complete && i.naturalWidth > 0 && vd && vd.readyState >= 2)`), 15000, 50);
          promptMs = played ? Date.now() - t0 : null;
          console.log(`        a card scrolled into view mid-run: its still + clip playing after ${promptMs ?? "> 15000"} ms`);
          if (!played) v.push("a card scrolled into view mid-run had no playing preview after 15 s");
          await js(`document.querySelector(".lib-scroll").scrollTop = 0; return true`);
        } else v.push("the line never showed");
        const fr = await sm;
        const away = paths.filter((p) => !seen.has(p));
        console.log(`        line texts ${J(fr.texts)}, names ${J(fr.aria.slice(0, 2))}; ${away.length} of 6 new cards never on screen`);
        if (!away.length) return [...v, "every new card was on screen — proved nothing"];
        // a window this narrow folds the slot's words to the count; the line's own name says what it is
        if (!fr.texts.length || !fr.texts.every((t) => /^(Making previews)?\d+ \/ \d+$/.test(t || ""))) v.push(`the status slot read ${J(fr.texts)}, want ("Making previews") "n / total"`);
        if (!fr.aria.length || !fr.aria.every((a) => /^progressbar\|Making previews\|Making previews: \d+ of \d+$/.test(a))) v.push(`the line's name ${J(fr.aria)}, want "Making previews"`);
        if (!fr.line.some((f) => f[1] != null)) v.push("the line never showed");
        else if (fr.line.at(-1)[1] != null) v.push("the line was still there at the end");
        // every card never scrolled into view: its still and its clip, nothing missing or failed
        await waitFor(async () => (await Promise.all(away.map((p) => http("GET", `/previews/status?path=${encodeURIComponent(p)}`))))
          .every((r) => r.json?.item && !r.json.item.missing.length), 60000, 500);
        for (const p of away) {
          const st = (await http("GET", `/previews/status?path=${encodeURIComponent(p)}`)).json;
          if (!st?.item) { v.push(`${path.basename(p)}: no status`); continue; }
          if (st.item.missing.length || st.item.failed.length) v.push(`${path.basename(p)} (never on screen): missing ${J(st.item.missing)}, failed ${J(st.item.failed)}`);
        }
        if (((await http("GET", "/library/ops")).json?.ops ?? [1]).length) v.push("an operation still listed at the end");
        // gone again: the cells after this one count the library's videos
        const mine = ((await http("GET", "/library")).json ?? []).filter((i) => paths.includes(i.videoPath) || fill.includes(i.videoPath));
        if (mine.length) await http("POST", "/library/trash", { items: mine });
      } finally {
        await http("POST", "/settings", { previewNotHovered: ["gif", "video", "image"], videoPreviewQuality: "high", cardSize });
        win.setSize(size[0], size[1]); await sleep(300);
      }
      return v;
    });

    // the now-playing line and the background work: the work shows first, the words flip between the two (a click, Enter),
    // cross-fading; the pick lasts while the work runs, a timed message shows over both for its life, the end brings the
    // now-playing line back. Motion off: the same, fading on opacity alone.
    await cell("libops:toggle — work first; a click or Enter flips to what's playing and back, cross-fading; the end brings what's playing back", async () => {
      const v = [];
      await opsIdle();
      const lib = (await http("GET", "/library")).json ?? [];
      const vids = lib.filter((i) => !i.isScene);
      if (vids.length < 2) return ["fewer than two library videos to play — proved nothing"];
      const clickWords = async () => {
        const p = await js(`const b = document.querySelector(".playlist-bar-head .status .st-wrap").getBoundingClientRect(); return { x: Math.round(b.right - 20), y: Math.round(b.y + b.height / 2) }`);
        win.webContents.sendInputEvent({ type: "mouseMove", ...p }); await sleep(30);
        win.webContents.sendInputEvent({ type: "mouseDown", ...p, button: "left", clickCount: 1 }); await sleep(30);
        win.webContents.sendInputEvent({ type: "mouseUp", ...p, button: "left", clickCount: 1 });
      };
      const flip = async (what, from, to, how, motion) => {
        const sm = js(`return ${MO.SAMPLE(LAYERS, 900)}`);
        await sleep(60); await how();
        const fr = await sm;
        // motion on, a press squeezes the words a little (scale) as they cross-fade: judged on their fade alone
        return motion ? [...MO.judge(`${what}: the ${from} leaving`, fr[from], { leave: true, maxMs: 400, still: false }), ...MO.judge(`${what}: the ${to} coming`, fr[to], { appear: true, maxMs: 400, still: false })]
          : [...MO.judge(`motion off, ${what}: the ${from} leaving`, fr[from], { leave: true }), ...MO.judge(`motion off, ${what}: the ${to} coming`, fr[to], { appear: true })];
      };
      try {
        for (const motion of [true, false]) {
          await http("POST", "/settings", { morphs: motion });
          await loadLibrary(true);
          await dbg(`ops([])`);
          // with the page open (another item each time, so a wallpaper-changed comes): the now-playing line follows it
          await http("POST", "/apply", { path: vids[motion ? 0 : 1].videoPath });
          if (!(await waitFor(async () => (await slot()).kind === "playing", 8000, 100))) return [...v, `nothing playing in the slot (${J(await slot())}) — proved nothing`];
          await dbg(`ops([{ id: "clips", phase: "low", done: 1, total: 6 }])`); await sleep(1100);
          let r = await slot();
          const M = motion ? "" : "motion off: ";
          if (r.kind !== "op" || !r.toggle || r.name !== "Show what's playing" || r.dot !== "0")
            v.push(`${M}work running beside what's playing: the slot is ${r.kind}, toggle ${r.toggle}, named "${r.name}", dot ${r.dot} (want the work, a toggle "Show what's playing", the first dot)`);
          if (motion) await shot("toggle-op");
          v.push(...await flip(`${M}a click`, "op", "playing", clickWords, motion));
          r = await slot();
          if (r.kind !== "playing" || r.name !== "Show the library's progress" || r.dot !== "1") v.push(`${M}after a click: ${r.kind}, named "${r.name}", dot ${r.dot}`);
          if (motion) { await sleep(150); await shot("toggle-playing"); }
          // the pick lasts while the work moves on
          await dbg(`ops([{ id: "clips", phase: "low", done: 2, total: 6 }])`); await sleep(400);
          if ((r = await slot()).kind !== "playing") v.push(`${M}a count moved and the slot went back to ${r.kind} (the pick should last)`);
          // the keyboard: focus it, Enter
          await js(`document.querySelector(".playlist-bar-head .status .st-wrap").focus(); return true`);
          v.push(...await flip(`${M}Enter`, "playing", "op", async () => { win.webContents.sendInputEvent({ type: "keyDown", keyCode: "Enter" }); await sleep(20); win.webContents.sendInputEvent({ type: "keyUp", keyCode: "Enter" }); }, motion));
          if ((r = await slot()).kind !== "op") v.push(`${M}Enter left the slot on ${r.kind} (want the work)`);
          // a timed message over both, then back to the pick
          if (motion) {
            await dbg(`status("Applied: probe", true)`); await sleep(300);
            if ((r = await slot()).kind !== "status" || r.toggle) v.push(`a timed message: the slot is ${r.kind}, toggle ${r.toggle} (want the message, no toggle)`);
            await sleep(5600);
            if ((r = await slot()).kind !== "op" || !r.toggle) v.push(`the message's 5 s over: the slot is ${r.kind}, toggle ${r.toggle} (want the work again, a toggle)`);
          }
          // the work ends: what's playing comes back, not a toggle
          v.push(...await flip(`${M}the work ending`, "op", "playing", () => dbg(`ops([])`), motion));
          await sleep(300);
          if ((r = await slot()).kind !== "playing" || r.toggle) v.push(`${M}the work over: the slot is ${r.kind}, toggle ${r.toggle} (want what's playing, plain)`);
        }
      } finally {
        await http("POST", "/settings", { morphs: true });
        await http("POST", "/stop");
      }
      return v;
    });

    // the lines on the top bar's bottom edge cover its border: the edge's own pixel row, captured, holds no --surface0 pixel
    // while a line runs (Library: the operations' line; Browse: the load bar), and is the border's colour when none does —
    // with and without the wallpaper behind every tab. Pictures libops-edge-<case>.png (the edge, 8× zoomed by nearest)
    await cell("libops:edge — a running line covers the top bar's bottom border (no border pixel under it), the border shows without one", async () => {
      const v = [];
      await opsIdle();
      // the edge rows, captured as drawn (A) and again with the top bar's border taken away (B), every animation and video held
      // still between the two: the border shows exactly where they differ. (A colour match can't tell: the load bar's sweep fades
      // through the border's colour on its way to transparent, so a few of its own pixels match it, more or fewer by where
      // the sweep is when captured.) `share` = the share of the most differing device row (the border lands on one or two
      // of them at a fractional scale); and a zoomed picture of A
      const edge = async (name) => {
        const g = await js(`const tb = document.querySelector(".topbar").getBoundingClientRect(); return { bottom: tb.bottom, W: Math.floor(tb.width) }`);
        const y0 = Math.floor(g.bottom) - 3, rect = { x: 0, y: y0, width: g.W, height: 6 };
        // held still: the CSS animations and the videos (the live wallpaper plays behind the translucent bar under bg-live)
        const still = () => js(`window.__held = document.getAnimations().filter((a) => a.playState === "running"); for (const a of window.__held) a.pause();
          window.__heldV = [...document.querySelectorAll("video")].filter((x) => !x.paused); for (const x of window.__heldV) x.pause();
          await new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r))); return true`);
        const noBorder = (on) => js(`let s = document.getElementById("__noborder"); if (${on}) { s ??= document.head.appendChild(Object.assign(document.createElement("style"), { id: "__noborder" }));
          s.textContent = ".topbar { border-bottom-color: transparent !important; transition: none !important; }"; } else s?.remove();
          await new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r))); return true`);
        await still();
        let A, B;
        try { A = await win.webContents.capturePage(rect); await noBorder(true); B = await win.webContents.capturePage(rect); }
        finally { await noBorder(false); await js(`for (const a of window.__held ?? []) a.play(); for (const x of window.__heldV ?? []) x.play().catch(() => {}); return true`); }
        const { width: iw, height: ih } = A.getSize(), sf = iw / rect.width, a = A.toBitmap(), b = B.toBitmap();
        let share = 0, row = -1;
        for (let y = 0; y < ih; y++) {
          let hit = 0;
          for (let x = 0; x < iw; x++) { const o = (y * iw + x) * 4; if (Math.abs(a[o] - b[o]) + Math.abs(a[o + 1] - b[o + 1]) + Math.abs(a[o + 2] - b[o + 2]) > 24) hit++; }
          if (hit / iw > share) { share = hit / iw; row = y; }
        }
        fs.writeFileSync(path.join(OUT, `libops-edge-${name}.png`), A.crop({ x: 0, y: 0, width: Math.min(iw, Math.round(320 * sf)), height: ih })
          .resize({ width: Math.min(iw, Math.round(320 * sf)) * 8, height: ih * 8, quality: "good" }).toPNG());
        return { share, row, sf };
      };
      for (const live of [false, true]) {
        await http("POST", "/settings", { liveWallpaperBehindAllTabs: live });
        await loadLibrary(true);
        const L = live ? "bg-live" : "plain";
        await dbg(`ops([])`); await sleep(700);
        const none = await edge(`${L}-none`);
        await dbg(`ops([{ id: "clips", phase: "low", done: 3, total: 12 }])`); await sleep(1500);
        const line = await edge(`${L}-libops`);
        await dbg(`ops([])`); await sleep(900);
        // Browse's load bar: its page request held open (a stub that never answers), so it stays up
        await js(`${BS.SHIM} const f = window.fetch; window.fetch = (u, o) => String(u).split("?")[0].endsWith("/browse") && o?.method === "POST" ? new Promise(() => {}) : f(u, o); return true`);
        await tabTo("Browse");
        if (!(await waitFor(async () => js(`return !!document.querySelector(".loadbar")`), 1500, 50)))
          await js(`document.querySelector('.topbar [aria-label="Refresh"]')?.click(); return true`);
        const loading = await waitFor(async () => js(`return !!document.querySelector(".loadbar")`), 4000, 50);
        await sleep(400);
        const load = loading ? await edge(`${L}-loadbar`) : null;
        console.log(`        ${L}: the border's share of the edge row — no line ${none.share.toFixed(3)}, operations' line ${line.share.toFixed(3)}, load bar ${load?.share.toFixed(3) ?? "(none)"} (row ${none.row}, ×${none.sf})`);
        if (none.share < 0.5) v.push(`${L}: with no line the border is only ${(none.share * 100).toFixed(0)} % of the edge row — the check can't see the border, proved nothing`);
        if (line.share > 0.01) v.push(`${L}: the border still shows under the operations' line in ${(line.share * 100).toFixed(1)} % of the edge row (want none)`);
        if (!load) v.push(`${L}: Browse's load bar never showed — proved nothing`);
        else if (load.share > 0.01) v.push(`${L}: the border still shows under the load bar in ${(load.share * 100).toFixed(1)} % of the edge row (want none)`);
      }
      await http("POST", "/settings", { liveWallpaperBehindAllTabs: false });
      await loadLibrary();
      return v;
    });

    // ---- feedback beside what it's about: the Library's line in the playlist bar's head (components/BarStatus.tsx), every
    // other tab's words beside their control (components/Notice.tsx)
    const NOTE = (slot) => `const n = document.querySelector(${J(`[data-notice="${slot}"]`)}); if (!n || !n.getClientRects().length) return null;
      return { text: n.textContent, row: n.closest(".srow")?.querySelector(".slabel-row")?.firstChild?.textContent ?? null, filter: getComputedStyle(n).filter };`;
    // is a notice hanging under the top bar on top of what it hangs over (the filter column too): hit-tested at both its ends
    const ONTOP = `((n) => { const r = n.getBoundingClientRect(), pe = n.style.pointerEvents; n.style.pointerEvents = "auto";
      const on = [r.left + 6, r.right - 6].every((x) => document.elementFromPoint(x, r.top + r.height / 2) === n); n.style.pointerEvents = pe; return on; })`;
    // each row's top by its name, and what moved between two reads; `settled`: a read once the page stands still (its pictures and sizes in)
    const rowTops = () => js(`return [...document.querySelectorAll(".settings .srow")].filter((e) => e.getClientRects().length).map((e) => { const r = e.getBoundingClientRect();
      return [e.querySelector(".slabel-row")?.firstChild?.textContent ?? e.textContent.slice(0, 24), Math.round(r.top * 2) / 2, Math.round(r.height * 2) / 2]; })`);
    const movedRows = (a, b) => a.length !== b.length ? [`${a.length} → ${b.length} rows`]
      : a.flatMap((x, i) => x[1] !== b[i][1] || x[2] !== b[i][2] ? [`"${x[0]}" top ${x[1]} → ${b[i][1]}, height ${x[2]} → ${b[i][2]}`] : []);
    const settled = async (read) => { let a = await read();
      for (let i = 0, still = 0; i < 40 && still < 5; i++) { await sleep(150); const b = await read(); still = J(a) === J(b) ? still + 1 : 0; a = b; }
      return a; };

    await cell("notice:settings — on Settings a running operation's words and a result sit beside their row; nothing on the page moves, no status in the top bar", async () => {
      const v = [];
      await opsIdle();
      await loadLibrary(true);
      if (!(await js(`return typeof window.liascapeDbg?.notify === "function"`))) return ["no debug bridge (liascapeDbg.notify) — proved nothing"];
      await dbg(`ops([])`);
      await tabTo("Settings"); await sleep(600);
      if (await js(`return !!document.querySelector(".topbar .status")`)) v.push("a status slot in the top bar");
      const t0 = await settled(rowTops);
      await dbg(`ops([{ id: "clips", phase: "low", done: 2, total: 6 }])`);
      const op = await waitFor(async () => js(NOTE("op:clips")), 1000, 30);
      if (!op) v.push("the operation's words never showed beside a row within 1 s");
      else if (op.row !== "Video preview quality" || op.text !== "Making Low previews 2 / 6") v.push(`the operation's words: ${J(op)} (want "Making Low previews 2 / 6" in the "Video preview quality" row)`);
      await dbg(`notify("settings:reset", "Settings are back to their defaults")`);
      const res = await waitFor(async () => js(NOTE("settings:reset")), 1000, 30);
      if (!res) v.push("the reset's result never showed beside its button within 1 s");
      else if (res.row !== "Reset all settings" || res.text !== "Settings are back to their defaults") v.push(`the reset's result: ${J(res)}`);
      await sleep(400); await shot("notice-settings");
      const m0 = movedRows(t0, await rowTops());
      if (m0.length) v.push(`the two notices moved ${m0.length} of the page's ${t0.length} rows: ${m0.slice(0, 6).join("; ")}`);
      await js(`document.querySelector('[data-notice="op:clips"]')?.scrollIntoView({ block: "center" }); return true`); await sleep(300);
      fs.writeFileSync(path.join(OUT, "libops-notice-settings-op.png"), (await win.webContents.capturePage()).toPNG());
      await js(`document.querySelector('[data-notice="settings:reset"]')?.scrollIntoView({ block: "center" }); return true`); await sleep(200);
      fs.writeFileSync(path.join(OUT, "libops-notice-settings-reset.png"), (await win.webContents.capturePage()).toPNG());
      await js(`document.querySelector(".scroll:not(.lib-scroll)").scrollTop = 0; return true`); await sleep(200);
      // a real result: the cache picker's own button says it beside itself
      await js(`const l = document.querySelector('.settings [data-cache-line="thumbnails"] input') ?? document.querySelector(".settings [data-cache-line] input"); if (l && !l.checked) l.click(); return true`);
      await sleep(150);
      const cleared = await js(`const b = document.querySelector("[data-cache-clear]"); if (!b || b.disabled) return null; b.click(); return true`);
      if (!cleared) v.push("the cache's Clear selected isn't usable — its result proved nothing");
      else if (!(await waitFor(() => js(`const n = document.querySelector("[data-cache-freed]"), b = document.querySelector("[data-cache-clear]"); if (!n || +getComputedStyle(n).opacity < 0.9) return false;
        const r = n.getBoundingClientRect(), c = b.getBoundingClientRect(); return /Freed|Nothing to free/.test(n.textContent) && r.top < c.bottom && r.bottom > c.top;`), 1000, 30))) v.push("the cache clear's result never showed beside its button within 1 s");
      if (await js(`return !!document.querySelector(".topbar .status")`)) v.push("a status line in the top bar after the clear");
      const mv = movedRows(t0, await rowTops());
      if (mv.length && J(mv) !== J(m0)) v.push(`the cache clear's result moved ${mv.length} of the page's ${t0.length} rows: ${mv.slice(0, 6).join("; ")}`);
      await dbg(`ops([])`);
      if (!(await waitFor(async () => !(await js(NOTE("op:clips"))), 1500, 50))) v.push("the operation ended and its words stayed");
      await tabTo("Library");
      return v;
    });

    await cell("notice:look — a notice rises 4 px as it fades in and sinks as it leaves; motion off it only fades; bg-live shadows its words", async () => {
      const v = [];
      await opsIdle();
      for (const motion of [true, false]) {
        await http("POST", "/settings", { morphs: motion, liveWallpaperBehindAllTabs: !motion });
        await loadLibrary(true);
        await tabTo("Settings"); await sleep(600);
        const sm = js(`return ${MO.SAMPLE({ n: "[data-notice='settings:reset']" }, 1500)}`);
        await sleep(60);
        await dbg(`notify("settings:reset", "Settings are back to their defaults", 700)`);
        await sleep(motion ? 70 : 40); await shot(`notice-in-${motion ? "on" : "off"}`);
        await sleep(200);
        const look = await js(NOTE("settings:reset"));
        const fr = (await sm).n;
        const M = motion ? "motion on" : "motion off";
        v.push(...MO.judge(`${M}, the notice`, fr, { appear: true, leave: true, still: !motion, maxMs: motion ? 400 : 300 }));
        const ys = fr.filter((f) => f[1] != null).map((f) => f[3]);
        if (motion && !(ys.length && Math.max(...ys) - Math.min(...ys) >= 2)) v.push(`motion on: the notice never moved as it came and went (y ${Math.min(...ys)}–${Math.max(...ys)})`);
        if (!motion && !/drop-shadow/.test(look?.filter ?? "")) v.push(`bg-live: the notice's words have no shadow (filter ${look?.filter})`);
        if (!motion) { // the Library's line in the bar's head, over the wallpaper too
          await tabTo("Library");
          const f = await js(`const l = document.querySelector(".playlist-bar-head .status .st-lines"); return l ? getComputedStyle(l).filter : null`);
          if (!/drop-shadow/.test(f ?? "")) v.push(`bg-live: the playlist bar's status line has no shadow (filter ${f})`);
        }
      }
      await http("POST", "/settings", { morphs: true, liveWallpaperBehindAllTabs: false });
      await loadLibrary();
      return v;
    });

    await cell("bar:status:room — the playlist bar's line keeps its room: the head's other controls hold their place whatever it says", async () => {
      const v = [];
      await opsIdle();
      await loadLibrary(true);
      const HEAD = `const h = document.querySelector(".playlist-bar-head"), st = h.querySelector(".status");
        return { st: !!st, h: Math.round(h.getBoundingClientRect().height * 2) / 2, kids: [...h.querySelectorAll(":scope > :not(.pl-tip-slot)")].map((e) => Math.round(e.getBoundingClientRect().x * 2) / 2),
          text: st?.querySelector(".st-layer:not(.out)")?.textContent ?? null, over: st ? st.querySelector(".st-layer:not(.out)")?.getBoundingClientRect().left < st.getBoundingClientRect().left - 0.5 : null };`;
      await dbg(`ops([])`); await dbg(`status("")`); await sleep(500);
      const a = await js(HEAD);
      if (!a.st) return ["no status line in the playlist bar's head"];
      const says = [[`status("Applied: x")`, /^Applied: x$/], [`status(${J("Left · Tidal Glass Over The Old Harbour · Right · Night Train To The Northern Coast")})`, /^Left · Tidal Glass .* · Right · Night Train/], [`status(${J("Applied: " + "a long wallpaper name ".repeat(12))})`, /^Applied: a long/], [`ops([{ id: "clips", phase: "low", done: 1, total: 6 }])`, /1 \/ 6/]];
      for (const [s, want] of says) {
        await dbg(`status("")`); await dbg(s); await sleep(1000); // a message goes before an operation, which shows once it has run 0.5 s
        const b = await js(HEAD);
        if (!want.test(b.text ?? "")) v.push(`${s.slice(0, 40)}: the line says ${J(b.text)} — proved nothing`);
        if (J(b.kids) !== J(a.kids) || b.h !== a.h) v.push(`it says ${J(b.text?.slice(0, 40))}: the head's controls ${J(a.kids)} → ${J(b.kids)}, height ${a.h} → ${b.h}`);
        if (b.over) v.push(`it says ${J(b.text?.slice(0, 40))}: the words run out of the line's room`);
      }
      await dbg(`ops([])`); await dbg(`status("")`);
      return v;
    });

    await cell("bar:status:kept — a result said on another tab is still on the Library's line when it is opened within its 5 s, and ends then", async () => {
      const v = [];
      await loadLibrary(true);
      const line = () => js(`const s = document.querySelector(".playlist-bar-head .status"); return s?.getClientRects().length ? s.querySelector(".st-layer:not(.out)")?.textContent ?? null : null`);
      const before = await line();
      await js(`[...document.querySelectorAll(".tab")].find((t) => t.textContent.trim() === "Settings").click(); return true`); await sleep(600);
      if ((await line()) != null) return ["the Library's line shows on Settings — proved nothing"];
      const t0 = Date.now();
      if (!(await js(`return window.__say("scene-loudness-progress", { finished: true, cancelled: false, done: 2, total: 2 })`))) return ["no socket took the event — proved nothing"];
      await js(`[...document.querySelectorAll(".tab")].find((t) => t.textContent.trim() === "Library").click(); return true`);
      await sleep(900); // past what the page does as it shows, and the cross-fade
      const opened = await line(), at = Date.now() - t0;
      if (at > 4500) return [`read ${at} ms after it was said — proved nothing`];
      if (opened !== "Estimated the loudness of 2 scenes") v.push(`the Library opened: its line says ${J(opened)}, not the result`);
      await sleep(Math.max(0, 5600 - (Date.now() - t0)));
      const after = await line();
      if (after !== before) v.push(`after its 5 s the line says ${J(after)}, want ${J(before)} again`);
      console.log(`        before ${J(before)} | opened after ${at} ms ${J(opened)} | then ${J(after)}`);
      return v;
    });

    const LONG = "the backend said no, and then went on about it for a good while so that these words can't fit on the two lines a card has for them";
    // the failure on the item's card and in the open sidebar: their words, whether both have a Retry, the lines the card draws
    const failLook = (id) => js(`const c = ${cardOf(id)}?.querySelector("[data-card-failed]:not(.out)"), t = c?.querySelector(".dl-failed-text"), sd = document.querySelector(".side-panel [data-side-failed]:not(.leaving)");
      return { card: t?.textContent ?? null, lines: t ? Math.round(t.getBoundingClientRect().height / parseFloat(getComputedStyle(t).lineHeight)) : 0, retry: !!c?.querySelector("[data-retry]"),
        filter: t ? getComputedStyle(t).filter : null, side: sd?.querySelector(".side-crash-text")?.textContent ?? null, sideCut: sd ? sd.querySelector(".side-crash-text").scrollHeight > sd.querySelector(".side-crash-text").clientHeight + 1 : null,
        sideRetry: !!sd?.querySelector("[data-retry]"), modal: !!document.querySelector(".err-modal"), status: !!document.querySelector(".topbar .status") }`);
    const rightClick = (id) => js(`${cardOf(id)}.dispatchEvent(new MouseEvent("contextmenu", { bubbles: true, cancelable: true })); return true`);
    const shotBrowse = async (name) => fs.writeFileSync(path.join(OUT, `libops-${name}.png`), (await win.webContents.capturePage()).toPNG());

    await cell("notice:browseFail — a refused download shows on its card (its reason, Retry) and whole in its sidebar; Retry sends it again; a refused subscribe retries the subscribe", async () => {
      const v = [], ID = "940010";
      await browsePage({ dl: LONG }, "&own=940011");
      if (!(await waitFor(() => js(`return !!${cardOf(ID)}`), 5000))) return ["the fake Workshop's cards never came — proved nothing"];
      await js(`${cardOf(ID)}.querySelector(".dl-btn").click(); return true`);
      if (!(await waitFor(async () => (await failLook(ID)).card, 3000, 30))) return ["the card never showed the failed download"];
      await sleep(80); await shotBrowse("browsefail-in");
      await rightClick(ID); await sleep(900);
      let l = await failLook(ID);
      console.log(`        ${J(l)}`);
      const want = `Download failed: ${LONG}`;
      if (l.card !== want || l.lines !== 4) v.push(`the card says ${J(l.card)} on ${l.lines} lines (want the reason, 4 lines shown)`);
      if (!l.retry) v.push("no Retry on the card");
      if (l.side !== want || l.sideCut) v.push(`the sidebar says ${J(l.side)}${l.sideCut ? ", cut" : ""} (want the whole reason)`);
      if (!l.sideRetry) v.push("no Retry in the sidebar");
      if (l.modal) v.push("the error modal shows it too");
      if (l.status) v.push("a status line in the top bar");
      await shotBrowse("browsefail");
      const first = (await bCalls("/download"))[0]?.body;
      await js(`window.__b.dl = "hold"; ${cardOf(ID)}.querySelector("[data-card-failed] [data-retry]").click(); return true`);
      await sleep(500);
      const all = await bCalls("/download");
      if (all.length !== 2 || J(all[1].body) !== J(first)) v.push(`Retry sent ${J(all.slice(1).map((c) => c.body))} (want the first request again)`);
      l = await failLook(ID);
      if (l.card || l.side) v.push(`after Retry the failure stayed: card ${J(l.card)}, sidebar ${J(l.side)}`);
      if (!(await js(`return !!${cardOf(ID)}?.querySelector("[data-dl-label]")`))) v.push("after Retry the card shows no download running");
      // dismissed from the sidebar: gone from both
      await js(`window.__b.dl = "boom"; ${cardOf("940012")}.querySelector(".dl-btn").click(); return true`);
      await waitFor(async () => (await failLook("940012")).card, 3000, 30);
      await rightClick("940012"); await sleep(900);
      await js(`document.querySelector(".side-panel [data-side-failed] [aria-label=Dismiss]")?.click(); return true`); await sleep(500);
      l = await failLook("940012");
      if (l.card || l.side) v.push(`dismissed in the sidebar it stayed: ${J(l)}`);
      // an own copy's Subscribe: the item is in the library, its Steam subscription isn't
      await rightClick("940011"); await sleep(1000);
      await js(`window.__b.sub = "Steam said no"; return true`);
      const subBtn = `[...document.querySelectorAll(".side-panel .side-go")].find((b) => b.textContent.trim() === "Subscribe")`;
      if (!(await js(`const b = ${subBtn}; if (!b) return false; b.click(); return true`))) v.push("no Subscribe on the own copy's sidebar — its failure proved nothing");
      else {
        if (!(await waitFor(async () => (await failLook("940011")).side, 3000, 30))) v.push("a refused subscribe never showed in the sidebar");
        await sleep(400); l = await failLook("940011");
        if (l.side !== "Couldn't subscribe: Steam said no" || l.card !== l.side) v.push(`a refused subscribe: card ${J(l.card)}, sidebar ${J(l.side)}`);
        await js(`window.__b.sub = null; document.querySelector(".side-panel [data-side-failed] [data-retry]")?.click(); return true`); await sleep(500);
        const subs = await bCalls("/workshop/subscribe");
        if (subs.length !== 2 || subs.some((c) => c.body.workshopId !== "940011") || (await bCalls("/download")).length !== 3) v.push(`the subscribe's Retry sent ${J(subs.map((c) => c.body))}`);
        if ((await failLook("940011")).side) v.push("the subscribe's Retry worked and its failure stayed");
      }
      await loadLibrary();
      return v;
    });

    // the cells of a card asked for again while its download runs (window.__b.dl "wait")
    const running = (id) => js(`return !!${cardOf(id)}?.querySelector("[data-dl-label]")`);
    const asked = async (id) => (await bCalls("/download")).filter((c) => c.body.result.workshopId === id).map((c) => c.body.apply);
    const applied = async () => (await bCalls("/apply")).map((c) => c.body);
    const land = (id) => js(`window.__b.go[${J(id)}]({ videoPath: "/nowhere/fb-${id}.mp4", title: "fb-${id}" }); return true`);
    const dbl = (id) => js(`${cardOf(id)}.dispatchEvent(new MouseEvent("dblclick", { bubbles: true, cancelable: true })); return true`);
    // the notice that a play waits for its download (gone: null)
    const promise = (n) => `Plays once it's downloaded: fb-1-${n}`;
    const noticed = () => js(`return [...document.querySelectorAll("[data-notice=screens]")].find((e) => e.getClientRects().length && !e.classList.contains("out"))?.textContent.trim() ?? null`);
    const says = async (v, want, when) => { await sleep(400); const n = await noticed(); if (n !== want) v.push(`${when}: the notice says ${J(n)} (want ${J(want)})`); };
    const cancelCard = (id) => js(`const x = ${cardOf(id)}?.querySelector(".dl-x"); if (!x) return false; x.click(); return true`);
    // the cards ctrl-clicked, then the selection toolbar's Download: downloads that apply nothing
    const downloadSel = async (...ids) => {
      for (const id of ids) { await js(`${cardOf(id)}.dispatchEvent(new MouseEvent("click", { bubbles: true, cancelable: true, ctrlKey: true })); return true`); await sleep(100); }
      if (!(await waitFor(() => js(`return document.querySelectorAll(".scroll:not(.lib-scroll) .card.selected").length === ${ids.length}`), 2000))) throw new Error(`${J(ids)} never got selected — proved nothing`);
      await js(`document.querySelector(".sel-toolbar .btn.accent").click(); return true`); await sleep(400);
    };

    await cell("browse:dlTwice — a selection with a card still downloading asks for the others alone, and that card's Cancel stops it", async () => {
      const v = [], A = "940010", B = "940011";
      await browsePage({ dl: "wait" });
      if (!(await waitFor(() => js(`return !!${cardOf(A)} && !!${cardOf(B)}`), 5000))) return ["the fake Workshop's cards never came — proved nothing"];
      await downloadSel(A);
      if (!(await running(A)) || J(await asked(A)) !== J([false])) return [`the first download isn't running (asked ${J(await asked(A))}) — proved nothing`];
      await downloadSel(A, B);
      if (J(await asked(A)) !== J([false])) v.push(`the card still downloading was asked for ${(await asked(A)).length} times (want 1)`);
      if (J(await asked(B)) !== J([false]) || !(await running(B))) v.push(`the other card: asked ${J(await asked(B))}, running ${await running(B)} (want one plain download)`);
      if (!(await cancelCard(A))) v.push("no Cancel on the downloading card");
      await sleep(500);
      const off = await js(`return window.__b.aborted`);
      if (off.length !== (await asked(A)).length || off.some((x) => x !== A)) v.push(`Cancel stopped ${J(off)} of its ${(await asked(A)).length} requests`);
      if (await running(A)) v.push("cancelled, its card still shows a download");
      if (!(await running(B))) v.push("the other card's download went with it");
      await loadLibrary();
      return v;
    });

    await cell("browse:dlThenApply — a double-click on a card downloading plainly applies it once it is in, with no second request", async () => {
      const v = [], A = "940010", B = "940011", C = "940012";
      await browsePage({ dl: "wait" });
      if (!(await waitFor(() => js(`return !!${cardOf(A)} && !!${cardOf(C)}`), 5000))) return ["the fake Workshop's cards never came — proved nothing"];
      await downloadSel(A, B, C);
      if (await noticed()) v.push(`plain downloads say ${J(await noticed())}`);
      for (const [id, n] of [[A, 0], [A, 0], [B, 1], [C, 2]]) { await dbl(id); await says(v, promise(n), `a double-click on ${id}`); }
      for (const id of [A, B, C]) if (J(await asked(id)) !== J([false])) v.push(`${id} was asked for ${J(await asked(id))} (want its one plain download)`);
      if ((await applied()).length) v.push(`applied before it was in: ${J(await applied())}`);
      await land(A);
      await waitFor(async () => (await applied()).length, 5000);
      await sleep(400);
      if (J(await applied()) !== J([{ path: `/nowhere/fb-${A}.mp4`, screen: "all" }])) v.push(`in the library, ${A} was applied as ${J(await applied())} (want once, on all)`);
      if (await running(A)) v.push("in the library, its card still shows a download");
      await dbl(B); await says(v, promise(1), `${B} asked for again`);
      await cancelCard(B); await says(v, null, `${B} cancelled`);
      if ((await applied()).length !== 1) v.push(`a cancelled one was applied: ${J(await applied())}`);
      await dbl(C); await says(v, promise(2), `${C} asked for again`);
      await js(`window.__b.go[${J(C)}]({ error: "boom" }, 500); return true`); await says(v, null, `${C} failed (its card says it)`);
      if (!(await waitFor(async () => (await failLook(C)).retry, 3000, 30))) v.push("the failed one shows no Retry");
      else {
        await js(`${cardOf(C)}.querySelector("[data-card-failed] [data-retry]").click(); return true`); await sleep(400);
        if (J(await asked(C)) !== J([false, true])) v.push(`Retry after a failed download asked to be applied sent apply ${J((await asked(C)).slice(1))} (want true)`);
        // its own request applies it now: one more ask says so and adds no second /apply
        await dbl(C); await says(v, promise(2), `${C} asked for while its own request applies it`);
        await land(C); await waitFor(async () => !(await running(C)), 5000); await sleep(400);
        if ((await applied()).length !== 1) v.push(`${C}, applied by its own request, was applied again: ${J(await applied())}`);
      }
      await loadLibrary();
      return v;
    });

    await cell("browse:dlThenApply:base — a preset double-clicked while it downloads is applied once its base scene is there too", async () => {
      const v = [], [A, B, C, D, E] = [0, 1, 2, 3, 4].map((n) => String(940010 + n)), at = (id) => `/nowhere/fb-${id}`;
      await browsePage({ dl: "wait", presets: [] });
      if (!(await waitFor(() => js(`return !!${cardOf(A)} && !!${cardOf(E)}`), 5000))) return ["the fake Workshop's cards never came — proved nothing"];
      await downloadSel(A, B, C, D, E);
      const waits = async (id) => (await bCalls("/library/preset-base")).filter((c) => c.body.path === at(id)).length;
      // the preset in the library, its base still on its way
      const landed = async (id) => {
        await js(`window.__b.presets.push(${J(at(id))}); window.__b.go[${J(id)}]({ videoPath: ${J(at(id))}, title: "fb-${id}" }); return true`);
        return await waitFor(async () => (await waits(id)) || (await failLook(id)).card || !(await running(id)), 5000);
      };
      const base = (id, answer) => js(`const go = window.__b.go[${J("base:" + at(id))}]; if (!go) return false; go(${J(answer)}); return true`);
      const ended = async (id) => { if (!(await waitFor(async () => !(await running(id)), 5000))) v.push(`${id}: its card still shows a download`); await sleep(400); };
      for (const id of [A, B, C, D]) await dbl(id);
      await landed(A); await sleep(400);
      let l = await failLook(A);
      if (l.card) v.push(`its base on its way, its card says ${J(l.card)}`);
      if (!(await running(A)) || (await waits(A)) !== 1) v.push(`its base on its way: under way ${await running(A)}, ${await waits(A)} waits (want one)`);
      await dbl(A); await sleep(400); // the library has it by now: still the same ask
      if ((await failLook(A)).card) v.push(`asked again while it waits, its card says ${J((await failLook(A)).card)}`);
      if ((await applied()).length) v.push(`applied before its base was in: ${J(await applied())}`);
      await base(A, { inLibrary: true, reason: null }); // (this page's library reads go on saying it needs its base)
      await ended(A);
      if (J(await applied()) !== J([{ path: at(A), screen: "all" }])) v.push(`its base in, it was applied as ${J(await applied())} (want once, on all)`);
      if ((await failLook(A)).card) v.push(`applied, its card says ${J((await failLook(A)).card)}`);
      // the base failed
      await landed(B); await base(B, { inLibrary: true, reason: "Needs its base scene" }); await ended(B);
      l = await failLook(B);
      if (l.card !== "Can't play it: it needs its base scene" || !l.retry) v.push(`its base failed: its card says ${J(l)} (want why, with Retry)`);
      // deleted meanwhile
      await landed(C); await js(`window.__b.presets = window.__b.presets.filter((x) => x !== ${J(at(C))}); return true`);
      await base(C, { inLibrary: false, reason: null }); await ended(C);
      // cancelled meanwhile
      await landed(D);
      if (!(await cancelCard(D))) v.push("no Cancel on the card waiting for its base");
      await ended(D);
      if (!(await js(`return window.__b.aborted`)).includes("base:" + at(D))) v.push("Cancel left its wait going");
      for (const [id, what] of [[C, "deleted"], [D, "cancelled"]]) if ((await failLook(id)).card) v.push(`${what} meanwhile, its card says ${J((await failLook(id)).card)}`);
      if (await noticed()) v.push(`nothing left to play, the notice says ${J(await noticed())}`);
      // never asked to play: it ends as it lands
      await landed(E); await ended(E);
      if (await waits(E)) v.push("a plain download waited for its base");
      if ((await applied()).length !== 1) v.push(`applied in all: ${J(await applied())} (want the first alone)`);
      if (await js(`return !!document.querySelector(".err-modal")`)) v.push("an error modal is up");
      await loadLibrary();
      return v;
    });

    await cell("browse:dlThenApply:baseRead — a preset waiting for its base is applied once, whatever a library read says of it meanwhile", async () => {
      const v = [], [A, B, C, D] = [0, 1, 2, 3].map((n) => String(940010 + n)), at = (id) => `/nowhere/fb-${id}`;
      await browsePage({ dl: "wait", presets: [], based: [] });
      if (!(await waitFor(() => js(`return !!${cardOf(A)} && !!${cardOf(D)}`), 5000))) return ["the fake Workshop's cards never came — proved nothing"];
      await downloadSel(A, B, C, D);
      const waits = async (id) => (await bCalls("/library/preset-base")).some((c) => c.body.path === at(id));
      const go = (id, answer) => js(`window.__b.go[${J(id)}](${J(answer)}); return true`);
      const landed = (id) => go(id, { videoPath: at(id), title: `fb-${id}` });
      const ended = (id) => waitFor(async () => !(await running(id)), 5000);
      const reads = async (id) => { await landed(id); if (!(await ended(id))) throw new Error("the other download never ended, so no library read — proved nothing"); await sleep(200); };
      const appliedOnce = async (id, when) => { await sleep(400); const n = (await applied()).filter((c) => c.path === at(id)); if (J(n) !== J([{ path: at(id), screen: "all" }])) v.push(`${when}: applied as ${J(n)} (want once, on all)`); };
      // in the library, and the page's list hasn't got it: a read during the wait lists it, older than its base
      await dbl(A); await landed(A);
      if (!(await waitFor(() => waits(A), 5000))) return ["the first preset never waited for its base — proved nothing"];
      await js(`window.__b.presets.push(${J(at(A))}); return true`); await reads(C);
      await go("base:" + at(A), { inLibrary: true, reason: null }); await ended(A);
      await appliedOnce(A, "first listed while it waited");
      if ((await failLook(A)).card) v.push(`first listed while it waited, its card says ${J((await failLook(A)).card)}`);
      // listed with its base before the wait's answer: one more ask joins it
      await js(`window.__b.presets.push(${J(at(B))}); return true`);
      await dbl(B); await landed(B);
      if (!(await waitFor(() => waits(B), 5000))) return [...v, "the second preset never waited for its base — proved nothing"];
      await js(`window.__b.based.push(${J(at(B))}); return true`); await reads(D);
      await dbl(B); await sleep(400);
      if ((await applied()).some((c) => c.path === at(B))) v.push("asked again before the wait was over, it was applied past it");
      await go("base:" + at(B), { inLibrary: true, reason: null }); await ended(B);
      await appliedOnce(B, "asked again while it waited");
      await loadLibrary();
      return v;
    });

    await cell("browse:dlThenLink — a card's download and an import of its link are one: one request, one Cancel, an apply that waits for it", async () => {
      const v = [], A = "940010", B = "940011", url = (id) => `https://steamcommunity.com/sharedfiles/filedetails/?id=${id}`;
      const tab = async (t) => { await js(`[...document.querySelectorAll(".tab")].find((x) => x.textContent.trim() === ${J(t)}).click(); return true`); await sleep(700); };
      const imports = async () => (await bCalls("/library/import-link")).length;
      // pasted on the Library, its Import pressed, the dialog closed on the running import
      const importLink = async (id) => {
        await tab("Library");
        await js(`document.activeElement?.blur?.(); const dt = new DataTransfer(); dt.setData("text/plain", ${J(url(id))});
          document.body.dispatchEvent(new ClipboardEvent("paste", { clipboardData: dt, bubbles: true, cancelable: true })); return true`);
        if (!(await waitFor(() => js(`const b = document.querySelector("[data-import-go]"); return !!b && !b.disabled`), 4000))) throw new Error("the link's dialog never offered Import — proved nothing");
        await js(`document.querySelector("[data-import-go]").click(); return true`); await sleep(500);
        if (!(await js(`return !!document.querySelector("[data-import-link-progress]")`))) v.push(`${id}: the dialog shows no import running`);
        await js(`[...document.querySelectorAll(".imp-actions .btn.ghost")].find((b) => b.textContent.trim() === "Close")?.click(); return true`); await sleep(600);
        await tab("Browse");
        if (!(await waitFor(() => js(`return !!${cardOf(id)}`), 5000))) throw new Error("Browse's cards never came back — proved nothing");
      };
      await browsePage({ dl: "wait" });
      if (!(await waitFor(() => js(`return !!${cardOf(A)} && !!${cardOf(B)}`), 5000))) return ["the fake Workshop's cards never came — proved nothing"];
      await downloadSel(A);
      await importLink(A);
      if (await imports()) v.push("the link of a card still downloading sent an import of its own");
      if (!(await running(A))) v.push("the card's download doesn't show any more");
      await cancelCard(A); await sleep(500);
      const off = await js(`return window.__b.aborted`);
      if (J(off) !== J([A])) v.push(`the card's Cancel stopped ${J(off)} (want its one download)`);
      if (await running(A)) v.push("cancelled, its card still shows a download");
      // the other way round
      await importLink(B);
      if ((await imports()) !== 1 || !(await running(B))) v.push(`the link's import: ${await imports()} sent, its card shows it: ${await running(B)}`);
      await dbl(B); await says(v, promise(1), "a double-click on a card whose link is importing");
      if ((await asked(B)).length) v.push(`a double-click on a card whose link is importing asked for ${(await asked(B)).length} downloads (want none)`);
      await land(B);
      await waitFor(async () => (await applied()).length, 5000);
      if (J(await applied()) !== J([{ path: `/nowhere/fb-${B}.mp4`, screen: "all" }])) v.push(`the imported link was applied as ${J(await applied())} (want once, on all)`);
      await loadLibrary();
      return v;
    });

    await cell("browse:redownload — an empty download fetched again: its Browse card's Cancel stops it, a double-click meanwhile applies it once it is whole", async () => {
      const v = [], A = "940010";
      await browsePage({ dl: "wait", empty: true }, `&own=${A}`);
      if (!(await waitFor(() => js(`return !!${cardOf(A)}`), 5000))) return ["the fake Workshop's cards never came — proved nothing"];
      await rightClick(A);
      const BTN = `document.querySelector(".side-panel [data-redownload]:not([aria-disabled=true]):not(:disabled)")`;
      const again = async () => { if (!(await waitFor(() => js(`return !!${BTN}`), 4000))) throw new Error("no Redownload to press in the sidebar — proved nothing");
        await js(`${BTN}.click(); return true`); await sleep(500); };
      const sent = () => bCalls("/library/redownload");
      await again();
      if ((await sent()).length !== 1 || !(await running(A))) return [`the redownload isn't running on its card (${(await sent()).length} sent) — proved nothing`];
      const it = (await js(`return (await (await fetch(${J(withToken(U + "/library"))})).json())[0]`)), words = `Plays once it's downloaded: ${it.title}`;
      await dbl(A); await says(v, words, "a double-click on the card being downloaded again");
      if (!(await cancelCard(A))) v.push("no Cancel on the card being downloaded again");
      await says(v, null, "cancelled"); await sleep(200);
      if (J(await js(`return window.__b.aborted`)) !== J(["redownload"])) v.push(`Cancel stopped ${J(await js(`return window.__b.aborted`))} (want the redownload)`);
      if (await running(A)) v.push("cancelled, its card still shows a download");
      const l = await failLook(A);
      if (l.modal || l.card) v.push(`cancelled, it says an error: ${J(l)}`);
      if ((await applied()).length) v.push(`cancelled, it was applied: ${J(await applied())}`);
      await again();
      await dbl(A); await dbl(A); await says(v, words, "asked for again");
      // the same item clicked on the Library: its line says it
      await js(`[...document.querySelectorAll(".tab")].find((x) => x.textContent.trim() === "Library").click(); return true`); await sleep(700);
      const LIB = `document.querySelector('[data-morph-id=${JSON.stringify("lib-" + it.videoPath)}]')`;
      if (!(await waitFor(() => js(`return !!${LIB}`), 4000))) v.push("the item's Library card never showed — its line proved nothing");
      else {
        await sleep(5000); // the asks on Browse said it on this line too
        await js(`${LIB}.click(); return true`); await sleep(900);
        const line = await js(`return document.querySelector(".playlist-bar-head .status .st-layer:not(.out)")?.textContent ?? null`);
        if (line !== words) v.push(`clicked on the Library, its line says ${J(line)} (want ${J(words)})`);
      }
      if ((await sent()).length !== 2 || (await bCalls("/download")).length) v.push(`${(await sent()).length} redownloads and ${(await bCalls("/download")).length} downloads sent (want 2 and none)`);
      if ((await applied()).length) v.push("applied before it was whole");
      await js(`window.__b.empty = false; window.__b.go.redownload({ done: true, openedInSteam: false, message: "Downloaded again" }); return true`);
      await waitFor(async () => (await applied()).length, 5000);
      await sleep(300);
      const want = [{ path: (await sent())[1].body.path, screen: "all" }];
      if (J(await applied()) !== J(want)) v.push(`whole again, it was applied as ${J(await applied())} (want ${J(want)})`);
      if (await js(`return !!document.querySelector(".err-modal")`)) v.push("an error modal is up");
      await loadLibrary();
      return v;
    });

    await cell("notice:browseFailLow — on a 16:9 thumbnail's low card the reason and its buttons fit above the title", async () => {
      const v = [], ID = "940010", theme = (await http("GET", "/settings")).json.theme;
      await http("POST", "/settings", { thumbnailAspect: "16:9" });
      try {
        await browsePage({ dl: LONG });
        if (!(await waitFor(() => js(`return !!${cardOf(ID)}`), 5000))) return ["the fake Workshop's cards never came — proved nothing"];
        await sleep(400); await js(`${cardOf(ID)}.querySelector(".dl-btn").click(); return true`);
        if (!(await waitFor(async () => (await failLook(ID)).card, 3000, 30))) return ["the card never showed the failed download"];
        await sleep(500); await shotBrowse("browsefail-low");
        const l = await js(`const c = ${cardOf(ID)}, n = c.querySelector("[data-card-failed]"), box = (e) => { const r = e.getBoundingClientRect(); return { l: r.left, t: r.top, r: r.right, b: r.bottom }; };
          const on = (e) => { const r = e.getBoundingClientRect(), h = document.elementFromPoint((r.left + r.right) / 2, (r.top + r.bottom) / 2); return !!h && e.contains(h); };
          const t = n.querySelector(".dl-failed-text"), re = n.querySelector("[data-retry]"), x = n.querySelector("[aria-label=Dismiss]");
          return { card: box(n), title: box(c.querySelector(".lib-title")), text: box(t), retry: box(re), x: box(x), lines: Math.round(t.getBoundingClientRect().height / parseFloat(getComputedStyle(t).lineHeight)), onRetry: on(re), onX: on(x), word: (w => w && getComputedStyle(w).display)(n.querySelector(".dl-retry-word")), name: re.getAttribute("aria-label"), tip: n.title }`);
        console.log(`        ${J(l)}`);
        if (l.word !== "none") v.push(`the low layout isn't in force on this ${l.card.b - l.card.t} px card (index.css @container dlfail)`);
        const parts = { "the reason": l.text, Retry: l.retry, "the dismiss": l.x };
        for (const [n, b] of Object.entries(parts)) if (b.t < l.card.t - 0.5 || b.l < l.card.l - 0.5 || b.r > l.card.r + 0.5 || b.b > l.title.t + 0.5) v.push(`${n} (${J(b)}) leaves the room above the title`);
        for (const [a, b] of [["the reason", "Retry"], ["the reason", "the dismiss"], ["Retry", "the dismiss"]]) { const p = parts[a], q = parts[b];
          if (Math.min(p.r, q.r) - Math.max(p.l, q.l) > 0.5 && Math.min(p.b, q.b) - Math.max(p.t, q.t) > 0.5) v.push(`${a} lies on ${b}`); }
        if (l.lines < 2) v.push(`${l.lines} lines of the reason (want 2 or more)`);
        if (!l.onRetry || !l.onX) v.push(`under the pointer: Retry ${l.onRetry}, the dismiss ${l.onX}`);
        if (l.name !== "Retry" || l.tip !== `Download failed: ${LONG}`) v.push(`Retry is named ${J(l.name)}, the tooltip ${J(l.tip)}`);
        await js(`window.__b.dl = "hold"; ${cardOf(ID)}.querySelector("[data-card-failed] [data-retry]").click(); return true`); await sleep(500);
        if ((await bCalls("/download")).length !== 2) v.push("Retry didn't send the download again");
        // what is seen of a short reason: each of its characters inside the box that clips it, no line dropped, clear of the rest
        const WHY = "Liascape's backend isn't answering";
        for (const [shape, size, light] of [["1:1", "Small"], ["1:1", "Medium"], ["1:1", "Medium", true], ["1:1", "Large"], ["16:9", "Small"], ["16:9", "Medium"], ["16:9", "Medium", true], ["16:9", "Large"]]) {
          await http("POST", "/settings", { thumbnailAspect: shape, cardSize: size, theme: light ? "Solarized Light" : theme });
          await browsePage({ dl: WHY });
          const at = `${shape} ${size}${light ? " light" : ""}`;
          if (!(await waitFor(() => js(`return !!${cardOf(ID)}`), 5000))) { v.push(`${at}: no cards — proved nothing`); continue; }
          await sleep(400); await js(`${cardOf(ID)}.querySelector(".dl-btn").click(); return true`);
          if (!(await waitFor(async () => (await failLook(ID)).card, 3000, 30))) { v.push(`${at}: the card never showed the failure`); continue; }
          await sleep(500); await shotBrowse(`browsefail-${shape.replace(":", "x")}-${size}${light ? "-light" : ""}`);
          const s = await js(`const c = ${cardOf(ID)}, n = c.querySelector("[data-card-failed]"), t = n.querySelector(".dl-failed-text"), WHY = ${J(WHY)};
            const box = (e) => { const r = e.getBoundingClientRect(); return { l: r.left, t: r.top, r: r.right, b: r.bottom }; }, T = box(t);
            const w = document.createTreeWalker(t, NodeFilter.SHOW_TEXT), chars = []; for (let x; (x = w.nextNode());) for (let i = 0; i < x.data.length; i++) { const r = document.createRange(); r.setStart(x, i); r.setEnd(x, i + 1); chars.push({ c: x.data[i], q: r.getClientRects()[0] }); }
            const seen = chars.slice(-WHY.length).filter((x) => x.c === " " || (x.q && x.q.width > 0 && x.q.top >= T.t - 1 && x.q.bottom <= T.b + 1.5 && x.q.left >= T.l - 0.5 && x.q.right <= T.r + 0.5)).map((x) => x.c).join("");
            return { w: n.clientWidth, h: n.clientHeight, all: t.textContent, seen, cut: t.scrollHeight - t.clientHeight, text: T, title: box(c.querySelector(".lib-title")), retry: box(n.querySelector("[data-retry]")), x: box(n.querySelector("[aria-label=Dismiss]")), card: box(n), word: getComputedStyle(n.querySelector(".dl-retry-word")).display !== "none" }`);
          console.log(`        ${at}: ${s.w}x${s.h}, seen ${J(s.seen)}, cut ${s.cut}, Retry ${s.word ? "word" : "icon"}`);
          if (s.all !== `Download failed: ${WHY}`) v.push(`${at}: the card says ${J(s.all)}`);
          if (s.seen !== WHY || s.cut > 1) v.push(`${at} (${s.w}x${s.h}): of the reason only ${J(s.seen)} is seen, ${s.cut} px of it cut`);
          const hit = (p, q) => Math.min(p.r, q.r) - Math.max(p.l, q.l) > 0.5 && Math.min(p.b, q.b) - Math.max(p.t, q.t) > 0.5, P = { "the reason": s.text, Retry: s.retry, "the dismiss": s.x, "the title": s.title }, K = Object.keys(P);
          for (let i = 0; i < 4; i++) for (let k = i + 1; k < 4; k++) if (hit(P[K[i]], P[K[k]])) v.push(`${at}: ${K[i]} lies on ${K[k]}`);
          for (const k of K) if (P[k].l < s.card.l - 0.5 || P[k].r > s.card.r + 0.5 || P[k].t < s.card.t - 0.5) v.push(`${at}: ${k} leaves the card`);
          const rw = s.retry.r - s.retry.l, rh = s.retry.b - s.retry.t, xw = s.x.r - s.x.l;
          if (rh < 25.5 || rw < (s.word ? 70 : 25.5) || xw < 25.5 || (s.h >= 140 && !s.word)) v.push(`${at}: Retry ${rw.toFixed(0)}x${rh.toFixed(0)}, the dismiss ${xw.toFixed(0)} wide`);
        }
        // every width a card may have: the last card made that wide, its words the longest ones
        const bad = await js(`const c = ${cardOf(ID)}, n = c.querySelector("[data-card-failed]"), t = n.querySelector(".dl-failed-text"), pic = n.parentElement, out = [], q = (s) => c.querySelector(s).getBoundingClientRect();
          const what = t.querySelector(".dl-failed-what"); if (!what) return ["no word for what failed — proved nothing"]; what.firstChild.data = "Couldn't unsubscribe: ";
          const hit = (p, r) => Math.min(p.right, r.right) - Math.max(p.left, r.left) > 0.5 && Math.min(p.bottom, r.bottom) - Math.max(p.top, r.top) > 0.5;
          for (const [shape, ratio, from, to] of [["1:1", 1, 114, 240], ["16:9", 9 / 16, 146, 320]]) for (let w = from; w <= to; w++) {
            pic.style.cssText = "width:" + w + "px;height:" + w * ratio + "px;aspect-ratio:auto";
            const b = { reason: t.getBoundingClientRect(), Retry: q("[data-card-failed] [data-retry]"), dismiss: q("[data-card-failed] [aria-label=Dismiss]"), title: q(".lib-title") }, k = Object.keys(b);
            if (Math.abs(n.clientWidth - w) > 1) { out.push(shape + " " + w + ": the card is " + n.clientWidth + " wide — proved nothing"); break; }
            if (t.scrollHeight - t.clientHeight > 1) out.push(shape + " " + w + ": " + (t.scrollHeight - t.clientHeight) + " px of the reason cut");
            for (let i = 0; i < 4; i++) for (let j = i + 1; j < 4; j++) if (hit(b[k[i]], b[k[j]])) out.push(shape + " " + w + ": the " + k[i] + " lies on the " + k[j]);
          }
          pic.style.cssText = ""; return out`);
        console.log(`        every width: ${bad.length} wrong${bad.length ? `: ${bad.slice(0, 8).join("; ")}` : ""}`);
        if (bad.length) v.push(`${bad.length} card widths wrong: ${bad.slice(0, 12).join("; ")}`);
      } finally { await http("POST", "/settings", { cardSize: "Medium", theme, thumbnailAspect: "1:1" }); await loadLibrary(); }
      return v;
    });

    await cell("notice:failOff — motion off, a card's failure fades in and out in place", async () => {
      const v = [], ID = "940010";
      await http("POST", "/settings", { morphs: false });
      try {
        await browsePage({ dl: "boom" });
        if (!(await waitFor(() => js(`return !!${cardOf(ID)}`), 5000))) return ["the fake Workshop's cards never came — proved nothing"];
        await sleep(400);
        const sm = js(`return ${MO.SAMPLE({ f: "[data-card-failed]" }, 1400)}`);
        await sleep(60); await js(`${cardOf(ID)}.querySelector(".dl-btn").click(); return true`);
        await sleep(700); await js(`document.querySelector("[data-card-failed] [aria-label=Dismiss]")?.click(); return true`);
        const fr = (await sm).f;
        console.log(`        ${MO.brief(fr)}`);
        v.push(...MO.judge("the card's failure", fr, { appear: true, leave: true }));
      } finally { await http("POST", "/settings", { morphs: true }); await loadLibrary(); }
      return v;
    });

    const gridMsg = () => js(`const n = document.querySelector("[data-grid-msg]:not(.out)"); if (!n) return null; const r = n.getBoundingClientRect(), s = n.closest(".scroll").getBoundingClientRect();
      return { kind: n.dataset.gridMsg, text: n.querySelector("span").textContent, inView: r.top >= s.top - 1 && r.bottom <= s.bottom + 1, cards: document.querySelectorAll(".scroll:not(.lib-scroll) .card:not(.skel-card):not([data-leaving])").length,
        skel: document.querySelectorAll(".scroll:not(.lib-scroll) .skel-card").length, modal: !!document.querySelector(".err-modal") }`);
    const tryAgain = () => js(`document.querySelector("[data-grid-msg] [data-retry]").click(); return true`);
    await cell("notice:browseGrid — a Browse read that fails says why in the grid; Try again brings its cards", async () => {
      const v = [];
      await browsePage({ browse: "The source is away", more: "none" });
      if (!(await waitFor(gridMsg, 4000, 50))) return [`no reason in the grid`];
      await sleep(400);
      const m = await gridMsg(); console.log(`        ${J(m)}`);
      if (m.kind !== "alone" || m.text !== "The source is away" || !m.inView) v.push(`the grid says ${J(m)}`);
      if (m.cards || m.skel) v.push(`${m.cards} cards and ${m.skel} placeholders beside the reason`);
      if (m.modal) v.push("the error modal shows it too");
      await shotBrowse("notice-browse-grid");
      const n = (await bCalls("/browse")).length;
      await js(`window.__b.browse = null; return true`); await tryAgain();
      if (!(await waitFor(async () => { const c = await js(`return document.querySelectorAll(".scroll:not(.lib-scroll) .card:not(.skel-card)").length`); return c >= 6; }, 4000))) v.push("Try again brought no cards");
      const again = (await bCalls("/browse")).slice(n);
      if (again[0]?.body.page !== 1) v.push(`Try again asked ${J(again.map((c) => c.body.page))} (want page 1)`);
      await loadLibrary();
      return v;
    });

    await cell("notice:browseMore — a next page that fails says so over the shown cards; Try again asks that page", async () => {
      const v = [];
      await browsePage({ more: "Page two is away" });
      if (!(await waitFor(gridMsg, 6000, 50))) return ["no reason for the failed page"];
      await sleep(500);
      const m = await gridMsg(); console.log(`        ${J(m)}`);
      if (m.kind !== "end" || m.text !== "Page two is away" || !m.inView) v.push(`the strip: ${J(m)}`);
      if (m.cards !== 6) v.push(`${m.cards} cards shown (want the first page's 6)`);
      if (m.skel) v.push(`${m.skel} placeholders still ask`);
      await shotBrowse("notice-browse-more");
      const n = (await bCalls("/browse")).length;
      await sleep(600);
      if ((await bCalls("/browse")).length !== n) v.push("the page is asked over and over after it failed");
      await js(`window.__b.more = null; return true`); await tryAgain();
      if (!(await waitFor(async () => ((await js(`return document.querySelectorAll(".scroll:not(.lib-scroll) .card:not(.skel-card)").length`)) > 6), 4000))) v.push("Try again brought no more cards");
      const again = (await bCalls("/browse")).slice(n);
      if (again[0]?.body.page !== 2) v.push(`Try again asked ${J(again.map((c) => c.body.page))} (want page 2)`);
      if (await gridMsg()) v.push("the page came and the reason stayed");
      await loadLibrary();
      return v;
    });

    await cell("notice:everyTab — what stopped the wallpaper, a refused drop and the loop toggle show under the carousel on Settings and Browse, moving nothing; the Library's line alone says it there", async () => {
      const v = [], lib = (await http("GET", "/library")).json ?? [], one = lib.find((i) => i.title === "k1");
      const say = (type, payload) => js(`return window.__say(${J(type)}, ${J(payload)})`);
      const SAYS = [
        ["the VRAM guard's stop", () => say("scene-vram-stopped", { path: one.videoPath, message: "it needed more video memory than was free" }), `Stopped k1: it needed more video memory than was free`, true],
        ["scenes blocked", () => say("scenes-blocked", { reason: "The scene renderer is missing" }), "Scenes can't play: the scene renderer is missing", true, () => say("scenes-blocked", { reason: null })],
        ["the low-VRAM hold", () => say("vram-hold", { message: "Low VRAM: the wallpapers are held until 768 MB are free" }), "Low VRAM: the wallpapers are held until 768 MB are free", true, () => say("vram-hold", { message: null })],
        ["a refused drop", () => js(`const d = new DataTransfer(); d.setData("text/uri-list", "about:nothing"); window.dispatchEvent(new DragEvent("drop", { dataTransfer: d, cancelable: true })); return true`), "Only files, folders and web links can be imported", true],
        ["the loop toggle", () => say("toggle-loop-current", { keep: true, message: "Looping this wallpaper" }), "Looping this wallpaper", false, () => say("toggle-loop-current", { keep: false, message: "Back to the playlist" })],
      ];
      const places = () => js(`return [...document.querySelectorAll(".topbar > *:not(.notice), .settings .srow, .scroll:not(.lib-scroll) .card")].filter((e) => e.getClientRects().length).map((e) => { const r = e.getBoundingClientRect(); return [Math.round(r.x * 2) / 2, Math.round(r.y * 2) / 2]; })`);
      const at = () => js(`const n = [...document.querySelectorAll("[data-notice=screens]")].filter((e) => e.getClientRects().length); if (!n.length) return null; const r = n[0].getBoundingClientRect(), s = document.querySelector(".screen-slot").getBoundingClientRect();
        return { n: n.length, text: n[0].textContent, out: n[0].classList.contains("out"), err: n[0].classList.contains("err"), under: r.top >= s.bottom - 1, near: r.left < s.right + 4 && r.right > s.left - 4, onTop: ${ONTOP}(n[0]), inWin: r.left >= 0 && r.right <= innerWidth && r.bottom <= innerHeight, cut: n[0].scrollWidth > n[0].clientWidth + 1 || n[0].scrollHeight > n[0].clientHeight + 1 }`);
      const gone = () => waitFor(async () => !(await at()), 9500, 60);
      const check = async (tab, w, says) => { for (const [what, act, want, err, undo] of says) {
        await gone(); const p0 = await settled(places);
        await act();
        const n = await waitFor(async () => { const x = await at(); return x && !x.out && x.text === want ? x : null; }, 1500, 30);
        if (!n) { v.push(`${tab} ${w}: ${what} never showed (${J(await at())}, want ${J(want)})`); await undo?.(); continue; }
        await sleep(350); const x = await at() ?? n;
        if (x.n !== 1 || !x.under || (w > 760 && !x.near) || !x.inWin || !x.onTop || x.cut || x.err !== err) v.push(`${tab} ${w}: ${what}: ${J(x)}`);
        const p1 = await places(), mv = p1.flatMap((x, i) => J(x) !== J(p0[i]) ? [`${J(p0[i])} → ${J(x)}`] : []);
        if (mv.length || p1.length !== p0.length) v.push(`${tab} ${w}: ${what} moved ${mv.length} of the page's ${p0.length} parts (now ${p1.length}): ${mv.slice(0, 4).join("; ")}`);
        if (what !== "the loop toggle") await shot(`everytab-${tab.toLowerCase()}-${w}-${what.split(" ").at(-1)}`);
        if (undo) await undo();
      } };
      const size = win.getContentSize();
      try {
        await browsePage(); // Browse on a fake list: a real one's late pictures and pages would move it
        await sleep(600); await check("Browse", 1400, SAYS);
        // its card says a failed download on Browse, the notice on Settings
        await gone(); await js(`window.__b.dl = "Steam refused the download"; return true`);
        await js(`document.querySelector(".scroll:not(.lib-scroll) .card .dl-btn").click(); return true`);
        if (!(await waitFor(() => js(`return !!document.querySelector("[data-card-failed]")`), 3000, 50))) v.push("the failed download never showed on its card — proved nothing");
        else if (await at()) v.push(`Browse: a failed download is on its card and in a notice too: ${J(await at())}`);
        await tabTo("Settings");
        const f = await waitFor(at, 1500, 30);
        if (!f || !/^Couldn't download .*Steam refused the download$/.test(f.text)) v.push(`Settings: the download that failed: ${J(f)}`);
        await sleep(500); await check("Settings", 1400, SAYS);
        win.setContentSize(761, 700); await sleep(600);
        await check("Settings", 761, SAYS.slice(0, 1));
        win.setContentSize(700, 700); await sleep(600); // the bar's rows have one height there, a notice of three lines its own, at the window's right edge
        await check("Settings", 700, [["a long reason", () => say("scene-vram-stopped", { path: one.videoPath, message: "it needed more video memory than was free, and it said so at such length that the words take three whole lines" }), `Stopped k1: ${"it needed more video memory than was free, and it said so at such length that the words take three whole lines"}`, true]]);
        win.setContentSize(761, 700); await sleep(600);
        await tabTo("Browse"); await sleep(900); await check("Browse", 761, SAYS.slice(0, 1));
        win.setContentSize(size[0], size[1]); await sleep(500);
        // the Library: its line, no second copy
        await loadLibrary(true);
        for (const [what, act, want, , undo] of SAYS.slice(0, 2)) {
          await act();
          const line = await waitFor(() => js(`const l = document.querySelector(".playlist-bar-head .status .st-layer:not(.out)"); return l?.textContent === ${J(want)}`), 1500, 30);
          if (!line) v.push(`Library: the line doesn't say ${what}`);
          if (await at()) v.push(`Library: ${what} is said twice: ${J(await at())}`);
          await shot(`everytab-library-${what.split(" ").at(-1)}`); if (undo) await undo();
        }
        // the screens not read yet: no carousel, the same place
        await loadLibrary(true, "&noScreens"); await tabTo("Settings"); await sleep(600);
        if (await js(`return !!document.querySelector("[data-screen-car]")`)) v.push("a carousel with no screens read — proved nothing");
        await check("Settings, no carousel", 1400, SAYS.slice(0, 1));
      } finally { win.setContentSize(size[0], size[1]); await loadLibrary(); }
      return v;
    });

    await cell("notice:undo — an Undo the backend refuses says why under its button on Browse", async () => {
      const v = [];
      const gone = ((await http("GET", "/library")).json ?? []).find((i) => /libops|k4/.test(i.title)) ?? ((await http("GET", "/library")).json ?? []).at(-1);
      await http("POST", "/library/trash", { items: [gone] });
      try {
        await browsePage({ undo: "Its files are gone from the trash" });
        const xs = () => js(`return [...document.querySelectorAll(".topbar > *:not(.notice)")].map((e) => Math.round(e.getBoundingClientRect().x * 2) / 2)`);
        if (!(await waitFor(() => js(`return !!document.querySelector(".topbar [aria-label=Undo]")`), 4000))) return ["no Undo button — proved nothing"];
        await sleep(400); const x0 = J(await xs());
        await js(`document.querySelector(".topbar [aria-label=Undo]").click(); return true`);
        const at = () => js(`const n = document.querySelector('.topbar > [data-notice=undo]'); if (!n) return null; const r = n.getBoundingClientRect(), u = document.querySelector(".topbar [aria-label=Undo]").getBoundingClientRect();
          return { text: n.textContent, under: r.top >= u.bottom - 1, near: r.left < u.right + 4 && r.right > u.left - 4, inWin: r.left >= 0 && r.right <= innerWidth, onTop: ${ONTOP}(n) }`);
        if (!(await waitFor(at, 1500, 30))) return ["the refusal never showed"];
        await sleep(350);
        const n = await at(); console.log(`        ${J(n)}`);
        if (n.text !== "Its files are gone from the trash" || !n.under || !n.near || !n.inWin || !n.onTop) v.push(`the refusal: ${J(n)}`);
        if (J(await xs()) !== x0) v.push("it moved the top bar's controls");
        await shot("notice-undo");
      } finally { await http("POST", "/library/undo"); await loadLibrary(); }
      return v;
    });
  } catch (e) {
    results.push({ name: "setup", v: [e.message] });
    console.log(`ERROR setup: ${e.message}`);
  }
  const fail = results.filter((r) => r.v.length).length;
  console.log(`LIBOPS pass=${results.length - fail} fail=${fail}`);
  fs.writeFileSync(path.join(OUT, "libops.json"), J(results, null, 1));
  app.exit(fail ? 1 : 0);
});
