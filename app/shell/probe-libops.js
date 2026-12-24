// The top bar's progress line for the library's background operations and its words in the top bar's status slot —
// `scripts/test-ui-matrix.sh --probe probe-libops.js` (the matrix's hermetic stack: private backend + headless liascape-player +
// this tree's UI). The line (app/ui/src/components/LibraryOpsLine.tsx) and the words (TopbarStatus.tsx) are driven by a real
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
//   libops:backfill  the previews made ahead of their cards (Web/PreviewBackfill.cs): six videos imported at once below the fold
//                    of a small window with "Not hovered" on the video: the real line shows "Making previews n / total" and
//                    goes; every card never scrolled into view has its still and its clip; a card scrolled into view mid-run
//                    plays its preview within a few seconds (logged: how long)
//   text:opCount     the slot's "n / total" eases between the backend's steps (components/EaseNumber.tsx roll={false}): a jump
//                    of eight counts through the numbers between, steps of one several a second never roll or fade, never
//                    past either end (motion on: the number trails the line's own count); motion off it is the line's count in every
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
async function waitFor(pred, ms = 8000, step = 100) {
  const end = Date.now() + ms;
  while (Date.now() < end) { try { if (await pred()) return true; } catch { /* retry */ } await sleep(step); }
  return false;
}

let win;
// a failed cell's last actions, console, failed requests, screenshot and DOM go to <LIASCAPE_OUT>/failures/<cell>/ (failure-recorder.js)
const rec = require("./failure-recorder").create({ out: process.env.LIASCAPE_OUT });
const js = (code) => win.webContents.executeJavaScript(`(async () => { ${code} })()`);
const shot = async (name) => fs.writeFileSync(path.join(OUT, `libops-${name}.png`), (await win.webContents.capturePage({ x: 0, y: 0, width: 1400, height: 180 })).toPNG());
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
const loadLibrary = async (debug = false) => {
  await win.loadURL(withToken(U + "/") + (debug ? "&debug&fakeOpsOnly" : ""));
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
  window.fetch = (u, o = {}) => String(u).split("?")[0].endsWith("/library/ops") && (o.method || "GET").toUpperCase() === "GET"
    ? Promise.resolve(new Response(JSON.stringify({ ops: [] }), { headers: { "Content-Type": "application/json" } })) : f(u, o);
  const W = window.WebSocket;
  window.WebSocket = class extends W {
    set onmessage(f) {
      super.onmessage = f && ((m) => { try { if (JSON.parse(m.data).type === "library-ops") return; } catch { /* not JSON */ } return f.call(this, m); });
    }
    get onmessage() { return super.onmessage; }
  };
})()`;

// the words in the top bar's status slot (the one coming in, not one fading out)
const WORDS = ".topbar > .status .st-op:not(.out)";
// every frame until the line has come and gone (≤ ms): the line, its words and its fill as motion-off.js's SAMPLE records them
// ([t, opacity, x, y, w, h] / [t, null]), the texts the words showed, the line's accessible name, whether a tab ever hung
// under the bar, and per frame how far the fill is from its count ([t, px])
// (the frames follow the words' layer through its fade out too: WORDS stops matching it once it is leaving)
const LINE_SAMPLE = (ms) => `(() => new Promise((res) => { const S = { line: ".libops", words: ".topbar > .status [data-st=op]", fill: ".libops-fill" }, out = { texts: [], aria: [], tab: 0, off: [] };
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
      const onBrowse = await js(`return { line: !!document.querySelector(".libops"), words: !!document.querySelector(".topbar > .status [data-st=op]") }`);
      // still: false — Browse's bar is a little shorter, and the line stays on its edge as it fades
      v.push(...MO.judge("leaving for Browse, the line", fr.line, { leave: true, still: false }).filter((x) => !/took/.test(x)));
      const ws = fr.fill.filter((f) => f[1] != null).map((f) => f[4]);
      if (ws.length > 1 && Math.max(...ws) - Math.min(...ws) > 1) v.push(`leaving for Browse the fill moved (${Math.min(...ws)} → ${Math.max(...ws)} px wide): it fades where it is`);
      if (onBrowse.line || onBrowse.words) v.push(`on Browse while it runs: line ${onBrowse.line}, words ${onBrowse.words} (want neither)`);
      const sm2 = js(`return ${MO.SAMPLE({ line: ".libops", words: ".topbar > .status [data-st=op]" }, 1300)}`);
      await sleep(60);
      await js(`[...document.querySelectorAll(".tab")].find((x) => x.textContent.trim() === "Library").click(); return true`);
      const fr2 = await sm2;
      v.push(...MO.judge("back on the Library, the line", fr2.line, { appear: true, still: false }).filter((x) => !/took/.test(x)));
      v.push(...MO.judge("back on the Library, the words", fr2.words, { appear: true }).filter((x) => !/took/.test(x)));
      await js(`window.liascapeDbg.ops([]); return true`); await sleep(800);
      return v;
    });

    // the slot's words and their layers: what it says, the classes of the layers in it, the controls right of it
    const SLOT = `const st = document.querySelector(".topbar > .status"); const live = st.querySelector(".st-layer:not(.out)");
      const wrap = st.querySelector(".st-wrap");
      return { kind: st.dataset.status, text: live?.textContent ?? null, title: live?.getAttribute("title") ?? null,
        toggle: wrap?.getAttribute("role") === "button", name: wrap?.getAttribute("aria-label") ?? null, dot: st.querySelector(".st-dots")?.dataset.on ?? null,
        right: [...document.querySelectorAll(".topbar > .status ~ *")].map((e) => { const b = e.getBoundingClientRect(); return [Math.round(b.x * 2) / 2, Math.round(b.width * 2) / 2]; }),
        line: document.querySelector(".libops")?.getAttribute("aria-label") ?? null };`;
    const slot = () => js(SLOT);
    const dbg = (call) => js(`return window.liascapeDbg.${call}`);
    const LAYERS = { hint: ".topbar > .status [data-st=hint]", op: ".topbar > .status [data-st=op]", status: ".topbar > .status [data-st=status]",
      playing: ".topbar > .status [data-st=playing]" };
    // a change of what the slot says: the one leaving fades out while the one coming fades in, neither moves
    const xfade = async (what, from, to, act) => {
      const sm = js(`return ${MO.SAMPLE(LAYERS, 900)}`);
      await sleep(60); await act();
      const fr = await sm;
      return [...MO.judge(`${what}: the ${from} leaving`, fr[from], { leave: true, maxMs: 400 }), ...MO.judge(`${what}: the ${to} coming`, fr[to], { appear: true, maxMs: 400 })];
    };

    await cell("libops:status — a status message, else the operation's words, else the hint; each change cross-fades, nothing right of it moves", async () => {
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
      if (J(r.right) !== right0) v.push(`the words came and the controls right of the slot moved: ${right0} → ${J(r.right)}`);
      await shot("status-op");
      v.push(...await xfade("a status message", "op", "status", () => dbg(`status("Applied: probe wallpaper")`)));
      r = await slot();
      if (r.kind !== "status" || r.text !== "Applied: probe wallpaper") v.push(`a message over the operation: the slot reads ${r.kind} "${r.text}"`);
      if (J(r.right) !== right0) v.push(`the message moved the controls right of the slot: ${J(r.right)}`);
      await shot("status-message");
      v.push(...await xfade("the message cleared", "status", "op", () => dbg(`status("")`)));
      r = await slot();
      if (r.kind !== "op") v.push(`the message cleared: the slot reads ${r.kind} "${r.text}" (want the operation again)`);
      win.setContentSize(900, 900); await sleep(600);
      r = await slot();
      if (r.text !== "1 / 6" || !/Making Low previews: 1 of 6/.test(r.title ?? "")) v.push(`900 px: the slot reads "${r.text}", tooltip "${r.title}" (want "1 / 6", the full wording in the tooltip)`);
      await shot("status-narrow");
      win.setContentSize(1400, 900); await sleep(600);
      await tabTo("Settings");
      r = await slot();
      if (r.kind !== "op" || !r.line) v.push(`on Settings: the slot reads ${r.kind}, the line ${r.line} (want both)`);
      await tabTo("Browse");
      await sleep(400);
      r = await slot();
      if (r.kind === "op" || r.line) v.push(`on Browse: the slot reads ${r.kind} "${r.text}", the line ${r.line} (want neither)`);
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
      const sm2 = js(`return ${MO.SAMPLE({ old: ".topbar > .status [data-op-id=clips]", next: ".topbar > .status [data-op-id=scene-loudness]" }, 900)}`);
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
          const N = ".topbar > .status .st-layer:not(.out) .st-op-n", m = motion ? "on" : "off";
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
          if (motion) { await sleep(110); await shot("text-opcount", ".topbar"); }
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
          // motion turned off with a count under way, its end unchanged (the OS's switch: it reaches the page within a frame)
          // a long count, so any frame of it tells a stop from the count's own finish; tried again when the switch came too late
          const far = (n) => dbg(`ops(${J([{ id: "clips", phase: "low", done: n, total: 1000 }])})`);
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
      const seen = () => js(`return { op: !!document.querySelector(".topbar > .status [data-st=op]"), line: !!document.querySelector(".libops") }`);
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
      const one = await js(`const op = document.querySelector(".topbar > .status [data-st=op]:not(.out)");
        return op && { text: op.textContent, n: !!op.querySelector(".st-op-n"), hidden: op.getAttribute("aria-hidden"), id: op.dataset.opId, line: !!document.querySelector(".libops") }`);
      console.log(`        single: ${J(one)}`);
      if (!one || one.text !== "Unsubscribing…" || one.n || one.id !== "unsubscribe") v.push(`the long single unsubscribe reads ${J(one)} (want "Unsubscribing…", no count)`);
      if (one?.line) v.push("the long single unsubscribe has a progress line");
      if (one && one.hidden === "true") v.push("with no line to speak for it, the slot's words are aria-hidden");
      await shot("single");
      // the same at 900 px (narrow: a count would show alone; one item shows its words)
      const size = win.getSize();
      win.setSize(900, size[1]); await sleep(600);
      const narrow = await js(`return document.querySelector(".topbar > .status [data-st=op]:not(.out)")?.textContent ?? null`);
      win.setSize(size[0], size[1]); await sleep(400);
      if (narrow !== "Unsubscribing…") v.push(`900 px: the single unsubscribe reads ${J(narrow)} (want "Unsubscribing…")`);
      // two items: the count and the line
      await dbg(`ops(${J([{ id: "unsubscribe", phase: "steam", done: 1, total: 3 }])})`); await sleep(900);
      const many = await js(`const op = document.querySelector(".topbar > .status [data-st=op]:not(.out)"); const l = document.querySelector(".libops");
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
        const p = await js(`const b = document.querySelector(".topbar > .status .st-wrap").getBoundingClientRect(); return { x: Math.round(b.right - 20), y: Math.round(b.y + b.height / 2) }`);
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
          await js(`document.querySelector(".topbar > .status .st-wrap").focus(); return true`);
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
        await js(`const f = window.fetch; window.fetch = (u, o) => String(u).split("?")[0].endsWith("/browse") && o?.method === "POST" ? new Promise(() => {}) : f(u, o); return true`);
        await tabTo("Browse");
        if (!(await waitFor(async () => js(`return !!document.querySelector(".loadbar")`), 1500, 50)))
          await js(`[...document.querySelectorAll(".pill")].find((p) => !p.classList.contains("active"))?.click(); return true`);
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
  } catch (e) {
    results.push({ name: "setup", v: [e.message] });
    console.log(`ERROR setup: ${e.message}`);
  }
  const fail = results.filter((r) => r.v.length).length;
  console.log(`LIBOPS pass=${results.length - fail} fail=${fail}`);
  fs.writeFileSync(path.join(OUT, "libops.json"), J(results, null, 1));
  app.exit(fail ? 1 : 0);
});
