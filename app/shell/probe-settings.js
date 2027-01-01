// Settings rows probe — `scripts/test-ui-matrix.sh --probe probe-settings.js` (the matrix's hermetic stack: private backend
// + headless liascape-player + this tree's UI; its HOME is the stack's, so the cache fixtures below never touch a real one).
//   rename:autoMute   Sound → the auto-mute switch is the row "Mute when other apps play audio" under the "Auto-mute" heading (no "Mute when other audio plays"), it saves autoMute
//   text:swap:<m>     the Volume row's hint (components/SwapText.tsx) swaps "70%" and "muted" in place: motion on the old words leave
//                     upwards through in-between opacities while the new rise in and the width morphs; off / reduced a cross-fade,
//                     nothing moves; the text is only ever the true one; a level change alone is instant; picture settings-text-swap-mid.png
//   text:wrapHint     the Transition style hint, a wrapped paragraph (SwapText block), follows a pick in its Select in place:
//                     motion on the old paragraph leaves upwards while the new rises in, off a cross-fade, nothing moves; the
//                     text is only ever the true one; picture settings-text-wraphint-mid.png. In a window narrow enough that one
//                     wording takes a line more than another, the hint keeps the tallest one's height: neither the row under
//                     it nor the Select moves in any frame of a pick; picture settings-text-wraphint-narrow.png
//   copy:feedback     Keyboard shortcuts' Copy turns into a green "Copied" and settles back to "Copy" (hooks/useCopied.ts, the
//                     sidebar pill's timing): the two faces roll (motion on) or only cross-fade (motion off, prefers-reduced-motion),
//                     the button keeps its width and the command beside it never moves
//   copy:commands     what lands on the clipboard: two shortcuts' commands
//   autostart:toggle  Startup → "Start with your desktop" at Basic, a whole-row themed checkbox: a click saves it and the stack's
//                     backend writes $XDG_CONFIG_HOME/autostart/liascape.desktop (the launcher's Exec, Liascape's marker); the
//                     stack's session is unknown, so the "unknown" note shows with the launcher's line and its Copy copies it;
//                     a second click removes the entry and the note; other.desktop beside it never changes
//   autostart:notes   each case's note from a stubbed GET /autostart: plain Hyprland / Sway (their line + Copy), already in
//                     the Hyprland config (shown off too, --success edge, no line), a liascape.desktop of the user's, no
//                     command (line + Copy); none where autostart runs or while it's off; --warn / --success edges, plain
//                     words; pictures settings-autostart-wontRun.png, settings-autostart-compositor.png
//   autostart:motion:<m>  the note on a click: motion on it rises in and fades out while the section under Startup glides
//                     down and back up (in-between frames); off and prefers-reduced-motion it only fades and the section
//                     takes its place at once; pictures settings-autostart-in-mid.png, -out-mid.png, -shown-<m>.png
//   autostart:look    the note's status glyph glows still (none under no-glow, never animates), its Copy glows hovered (none
//                     under no-glow), bg-live: a see-through fill; pictures settings-autostart-look*.png
//   tray:toggle       Startup → "Show a tray icon" at Basic, under "Start with your desktop": a whole-row themed checkbox,
//                     ticked with nothing saved (on by default); a click saves showTrayIcon off, a second on
//   tray:look         the row's checkbox ticked and hovered: its glow (none under no-glow), bg-live; pictures
//                     settings-tray-look*.png
//   settings:sceneFps  "Scene frame rate" shows with Play scenes on only, its default 15, and a new value is saved; no list of monitors
//   hint:transition   the Transition style hint explains only the chosen style; Settings has no Pre-measure scenes row
//   playtime:maxFloor:<where>  the maximum play time is 0 (off) or at least the minimum, in Settings (global) and the
//                     playlist window (its own rotation): a total typed under the minimum is a draft (shown, never saved)
//                     and leaving the fields saves the minimum; 0 saves "off"; the minimum raised past the maximum moves the
//                     maximum up with it at once (on screen and saved), lowered it leaves it; with "Switch when video ends"
//                     off ("Switch every") a smaller maximum is left alone until advance-on-end turns on
//   playtime:maxSteps:<where>  the maximum's − button, ↓ key and wheel stop at the minimum (nothing focused, or the field focused);
//                     what the fields show is what is saved after every step; a step up from "off" lands on the minimum; the
//                     minimum's + carries a maximum sitting on it up
//   loudness:target  the Loudness target goes up to 0 LUFS (typed 0 saves, + at 0 disabled), anything above clamps to 0 and below
//                     -70 to -70
//   playtime:scenesFloor  "Switch scenes and pictures after" is never 0: an all-zero entry is a draft that leaving drops,
//                     a 0 saved through the API comes back as 1 s
//   copy:sidebarPill  the Library sidebar's Workshop ID pill, which shares the feedback (hooks/useCopied.ts), still flips and copies
//   copy:look         hover glow, no-glow, bg-live (a see-through fill), "Copied" in --success; pictures settings-copy-*.png
//   bg:onePoll        the live background behind Settings (components/WallpaperBg.tsx) keeps one /current read open at a
//                     time while every answer is held 7 s, and reads again once the slow one answered
//   bg:removed        the background behind every tab, a played video deleted in the Library (Ctrl-click, Delete): the
//                     background leaves it for another library video (on screen, a frame decoded), and with every video
//                     deleted it goes dark (no video); Undo puts the library back
//   bg:removedOutside the same video trashed by a POST /library/trash the page didn't make (another window, a client): the open
//                     Library drops its card and the background leaves the video; the POST /library/undo brings the card back
//   bg:fileGone       the playing video's file deleted under it: a fresh load shows another library video, not the
//                     vanished file's error
//   vram:stopShows    "Stopped scene shows" (Expert) sits right under the video memory cap and only while the
//                     cap is on: the shared Segmented switch, Last frame / Nothing, Last frame by default; a click on Nothing
//                     saves sceneVramStopShows; at Advanced it hides and the value stays
//   vram:capMax:<m>   "Video memory cap (MiB)" is bounded by the card's VRAM: the stack's fake card (8192 MiB, test-ui-matrix.sh
//                     vram.json) reaches /player-engine vram.total_mib, the field's max is 8192 and a saved 20000 shows as 8192
//                     with a line saying why (the saved 20000 kept), the player's guard (player.scene_vram_limit_mib) gets
//                     8192; 4096 typed is saved, goes to the player at once and the line leaves; a stubbed smaller card
//                     (2048 MiB, read after the tab shows) makes 2048 the max and brings the line back (motion on: it rises
//                     and fades through in-between frames; off / prefers-reduced-motion: opacity only); an unknown total
//                     makes 65536 the max with its own line; picture settings-vram-cap-<m>.png
//   fonts:gone        no "Use Windows fonts in scenes" / "Windows fonts folder" row at any level, old keys in settings.json
//                     bring none back (scene fonts come from fontconfig)
//   levels:rows       each row the Settings re-tier moved (and a neighbour that stayed) shows from exactly its level; a
//                     stored "steamcmd" or "steampage" download mode (dropped) brings back none of its rows at any level
//   levels:volumeKey  "Volume keys change" at its default offers no reset; changed, its reset puts "auto" back
//   levels:noEmptySection  at every level no section heading shows without a row; Video and Startup open at
//                     Basic with one row each, Playback with "Pause behind windows"; pictures settings-levels-<level>-<n>.png
//   cache:lines       Housekeeping's cache picker: one line per cache (AppOps.CacheCategories) with its words, a themed tick
//                     and the size of exactly its folder on disk (the shader cache's absent folder reads "Empty"); the
//                     thumbnails ticked by default, nothing else; /cache/size agrees with the disk
//   cache:disabled    "Clear selected" is off with nothing ticked or only empty caches ticked, on otherwise (ticks by click)
//   cache:clear:<m>   a clear deletes exactly the ticked caches' files (the unticked ones, logs, history-*, src and we-ref
//                     stay), each cleared size eases down to "Empty" — motion on it counts down through in-between sizes and
//                     "Empty" rolls in; off / prefers-reduced-motion it only cross-fades — the button then turns off and
//                     "Freed N" appears; pictures settings-cache-mid-*.png, settings-cache-done-*.png
//   cache:look        a line's hover glow (and none under no-glow), the size and "Freed" in theme colours, bg-live: the
//                     lines add no fill of their own over the section card; pictures settings-cache-*.png
//   crash:count       Housekeeping's "Clear crash marks" row (Settings.tsx CrashMarks): s1 and s2 marked crashed in their index
//                     entries → its ghost button reads "Clear 2 marks", on; nothing marked → "No crash marks", off
//   crash:clear:<m>   a real click on it lifts both marks (the index entries, /library), the button turns off and its words swap
//                     to "No crash marks" — motion on they roll; off / prefers-reduced-motion they only cross-fade — the button
//                     keeps its width and place. Pictures settings-crash-mid-*.png, settings-crash-done-*.png
//   crash:look        hovered it glows (none under no-glow), its words in --text; off it dims and never glows; bg-live: its
//                     fill is see-through. Pictures settings-crash-*.png
//   mute:reset        the Volume row's reset unmutes and puts the level at 100 %; shown only while muted or off 100 %
//   mute:row:<level>  Sound has no "Mute wallpapers" checkbox row; the Volume row ends in the shared mute chip (button.side-mute,
//                     components/MuteButton.tsx) after the slider, 32 px, on the slider's centre line, at the row's control edge;
//                     a click saves noAudio and dims the slider, the hint ("muted") and "Audio normalization" but not the chip,
//                     a second click un-mutes
//   mute:motion:<m>   motion on: the new glyph pops through in-between sizes on a click (transform / opacity only); off and
//                     prefers-reduced-motion: it only swaps; nothing pops on load; pictures settings-mute-motion-*.png
//   mute:look         the chip's accent fill while sound plays (--accent / --accent-fg), see-through and --text while muted, hover
//                     glow (none under no-glow), bg-live; pictures settings-mute-look-*.png
//   watched:focus     Watched folders off screen, the focus just above it: Tab lands on its row's "Copy files" box (scrolled
//                     into view) and keeps the focus and its ring, Space ticks it (saved); scrolled out of view, the same
//                     element still has the focus
// Exit 1 on any FAIL. LIASCAPE_ONLY = a regex over the cell names.
const { app, BrowserWindow, clipboard, session } = require("electron");
const { cellGate } = require("./thermal-gate"); // each cell waits while the system SSD is hot (test-ui-matrix.sh). Guard: scripts/test-lock-thermal.sh
const fs = require("fs");
const path = require("path");

const E = process.env;
const U = E.LIASCAPE_URL;
const { withToken, authHeaders } = require("./api-auth"); // the backend's API token (.claude/rules/backend/api.md § Security)
const MO = require("./motion-off");
const net = require("net");
const OUT = E.LIASCAPE_OUT;
const ONLY = require("./cell-filter")(E); // --only, and on a parallel stack its share of the cells (cell-filter.js)
const BS = require("./browse-source"); // only(name): show one Browse source through its Sources row
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const J = JSON.stringify;
app.setPath("userData", path.join(OUT, "electron-user-data"));

async function http(method, p, body) {
  try {
    const r = await fetch(U + p, { method, headers: authHeaders({ "Content-Type": "application/json" }), body: body === undefined ? undefined : J(body) });
    let json = null; try { json = await r.json(); } catch { /* empty */ }
    return { status: r.status, json };
  } catch (e) { return { status: 0, json: null, error: e.message }; }
}
// how long a save may take to land: an atomic write + fsync, which on a busy disk (another process's heavy writes to the
// same btrfs) took 3–16 s for one POST /settings, the page's saves queued behind each other. A ceiling only: the
// waits end the moment the value is saved.
const SAVE_MS = 20000;
async function waitFor(pred, ms = 8000, step = 100) {
  const end = Date.now() + ms;
  while (Date.now() < end) { try { if (await pred()) return true; } catch { /* retry */ } await sleep(step); }
  return false;
}
// never prints a /settings response: only the single non-secret fields asked for
const field = async (k) => ((await http("GET", "/settings")).json ?? {})[k];
const setSettings = (patch) => http("POST", "/settings", patch); // a partial body merges

let win;
// a failed cell's last actions, console, failed requests, screenshot and DOM go to <LIASCAPE_OUT>/failures/<cell>/ (failure-recorder.js)
const rec = require("./failure-recorder").create({ out: process.env.LIASCAPE_OUT });
const js = (code) => win.webContents.executeJavaScript(`(async () => { ${code} })()`);
const send = (e) => win.webContents.sendInputEvent(e);
const mv = async (x, y, ms = 0) => { send({ type: "mouseMove", x: Math.round(x), y: Math.round(y) }); if (ms) await sleep(ms); };
async function clickAt(x, y) {
  await mv(x, y, 60);
  send({ type: "mouseDown", x: Math.round(x), y: Math.round(y), button: "left", clickCount: 1 }); await sleep(40);
  send({ type: "mouseUp", x: Math.round(x), y: Math.round(y), button: "left", clickCount: 1 });
}
async function reducedMotion(on) {
  const d = win.webContents.debugger;
  if (!d.isAttached()) d.attach("1.3");
  await d.sendCommand("Emulation.setEmulatedMedia", { features: [{ name: "prefers-reduced-motion", value: on ? "reduce" : "" }] });
}
async function shot(name, rect) {
  const img = await win.webContents.capturePage(rect);
  fs.writeFileSync(path.join(OUT, `settings-${name}.png`), img.toPNG());
}

// page helpers (installed per load): rows by label, an element brought to the middle of the view
const HELPERS = `
  window.__x = {
    sleep: (ms) => new Promise((r) => setTimeout(r, ms)),
    label: (r) => r.querySelector(".slabel-row")?.firstChild?.textContent?.trim(),
    row(label) { return [...document.querySelectorAll(".settings .srow")].find((r) => this.label(r) === label); },
    async show(el) { if (!el) return null; el.scrollIntoView({ block: "center" }); await this.sleep(500);
      const r = el.getBoundingClientRect(); return { x: r.x + r.width / 2, y: r.y + r.height / 2, l: r.left, t: r.top, w: r.width, h: r.height }; },
    async tab(name) { [...document.querySelectorAll(".tab")].find((t) => t.textContent.trim() === name)?.click(); await this.sleep(500); },
  }; true`;
// Settings shows its rows before the store's settings and the player's status arrive (a row they hide is simply absent
// until then), so a load waits for both: the level on screen is the saved one, and the view's /player-engine answered.
// No fixed pause covers a loaded box and a stalled disk holds them for seconds, so the wait is long; it ends the moment
// both are in.
async function load() {
  await win.loadURL(withToken(U + "/"));
  for (let i = 0; i < 100 && !(await js(`return !!document.querySelector(".tab")`)); i++) await sleep(100);
  await js(HELPERS);
  await js(`await window.__x.tab("Library"); return true`);
  await js(`const of = window.fetch.bind(window); window.__engineRead = 0; window.__engineAsked = [];
    window.fetch = (u, o) => !String(u).includes("/player-engine") ? of(u, o)
      : (window.__engineAsked.push(Math.round(performance.now())), of(u, o))
        .finally(() => { window.__engineRead++; }); return true`);
  const level = (await field("settingsLevel")) ?? "standard";
  const ready = await js(`await window.__x.tab("Settings");
    for (let i = 0; i < 300 && !(document.querySelector(".settings .srow") && window.__engineRead > 0
      && document.querySelector("[data-settings-level]")?.dataset.settingsLevel === ${J(level)}); i++) await window.__x.sleep(100);
    await new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r)));
    return { rows: !!document.querySelector(".settings .srow"), engine: window.__engineRead > 0, level: document.querySelector("[data-settings-level]")?.dataset.settingsLevel,
      engineAskedAgo: window.__engineAsked.map((t) => Math.round(performance.now()) - t) }`);
  if (!ready.rows || !ready.engine || ready.level !== level) throw new Error(`Settings never got ready (${J(ready)}, saved level ${J(level)})`);
  await sleep(700);
}
const has = (label) => js(`return !!window.__x.row(${J(label)})`);

// per frame for at least `ms`: the copy-like control `sel` (its faces' opacity + vertical offset, its width / left, data-copied)
// and a neighbour `near` (its layout left, so a pressed button's squeeze isn't a move) — what the eye sees while the words
// change. It goes on until the control turned "Copied" and is back at rest for 8 frames (up to `cap`): on a loaded box the
// click lands late, and a fixed window can end mid-hold ("never settled back").
const SAMPLE = (sel, near, ms, cap = ms + 3000) => `(() => new Promise((res) => { const out = []; const t0 = performance.now(); let seenOn = false, rest = 0;
  const f = () => { const t = Math.round(performance.now() - t0), b = document.querySelector(${J(sel)}), n = ${near ? `document.querySelector(${J(near)})` : "null"};
    if (!b) out.push({ t, gone: true });
    else { const r = b.getBoundingClientRect();
      const row = { t, on: b.hasAttribute("data-copied"), w: +r.width.toFixed(2), x: +r.x.toFixed(2), nx: n ? n.offsetLeft : null,
        faces: [...b.querySelectorAll(".xfade > *")].map((x) => { const cs = getComputedStyle(x); return { o: +(+cs.opacity).toFixed(3), ty: +new DOMMatrix(cs.transform).f.toFixed(2), tf: cs.transform, tx: x.textContent }; }) };
      out.push(row); seenOn ||= row.on;
      rest = seenOn && !row.on && row.faces[0]?.o >= 0.95 && row.faces[1]?.o <= 0.05 && Math.abs(row.faces[0].ty) <= 0.3 ? rest + 1 : 0; }
    if (t < ${ms} || (t < ${cap} && rest < 8)) requestAnimationFrame(f); else res(out); };
  requestAnimationFrame(f); }))()`;
const mid = (o) => o > 0.05 && o < 0.95;
// a face's change of state in the frames: how many in-between opacity frames, how many off-rest offsets, how long it took
function swap(fr, i, from, to) {
  const k0 = fr.findIndex((f) => f.faces?.[i] && (from ? f.faces[i].o < 0.95 : f.faces[i].o > 0.05));
  if (k0 < 0) return null;
  const k1 = fr.findIndex((f, k) => k >= k0 && f.faces?.[i] && (to ? f.faces[i].o >= 0.95 : f.faces[i].o <= 0.05));
  const part = fr.slice(Math.max(0, k0 - 1), k1 < 0 ? undefined : k1 + 1);
  return { mids: part.filter((f) => mid(f.faces[i].o)).length, moved: part.filter((f) => Math.abs(f.faces[i].ty) > 0.3).length,
    rolled: part.filter((f) => Math.abs(f.faces[i].ty) > 0.3 && mid(f.faces[i].o)).length,
    ms: k1 < 0 ? null : fr[k1].t - fr[Math.max(0, k0 - 1)].t, done: k1 >= 0 };
}
// the frames' verdict for one copy / cache swap: `onIdx` = the face that comes in, `back` = it must also settle back
function judgeSwap(name, fr, mode, { onIdx = 1, back = true, steady = true } = {}) {
  const v = [];
  if (!fr.length || fr.some((f) => f.gone)) return [`${name}: the control left the page`];
  const offIdx = onIdx === 1 ? 0 : 1;
  const inn = swap(fr, onIdx, false, true), out = swap(fr, offIdx, true, false);
  if (!inn?.done) return [`${name}: the new words never fully showed (${brief(fr, onIdx)})`];
  if (!out?.done) v.push(`${name}: the old words never left (${brief(fr, offIdx)})`);
  if (!inn.mids) v.push(`${name}: the new words popped in — no in-between frame (${brief(fr, onIdx)})`);
  if (out && !out.mids) v.push(`${name}: the old words popped out — no in-between frame (${brief(fr, offIdx)})`);
  // a face keeps its words while it shows: the leaving one fades out as it read, never rewritten mid-fade
  for (const i of [0, 1]) {
    const seen = [...new Set(fr.filter((f) => f.faces[i] && f.faces[i].o > 0.05).map((f) => f.faces[i].tx))];
    if (seen.length > 1) v.push(`${name}: face ${i} changed its words while shown (${J(seen)})`);
  }
  if (mode === "on" && inn.rolled < 2) v.push(`${name}: motion on, the new words didn't roll in (${inn.rolled} frames mid-roll)`);
  if (mode !== "on") {
    const moved = fr.filter((f) => f.faces.some((x) => x.tf !== "none" && Math.abs(x.ty) > 0.01));
    if (moved.length) v.push(`${name}: motion ${mode}, the words moved in ${moved.length} frames (${J(moved[0].faces)})`);
    if (inn.ms != null && inn.ms > 300) v.push(`${name}: motion ${mode}, the fade took ${inn.ms} ms (want ≈ 120)`);
  }
  if (steady) {
    const ws = fr.map((f) => f.w), xs = fr.map((f) => f.x), ns = fr.map((f) => f.nx).filter((x) => x != null);
    if (Math.max(...ws) - Math.min(...ws) > 0.5) v.push(`${name}: the button's width changed (${Math.min(...ws)}–${Math.max(...ws)} px)`);
    if (Math.max(...xs) - Math.min(...xs) > 0.5) v.push(`${name}: the button moved (${Math.min(...xs)}–${Math.max(...xs)} px)`);
    if (ns.length && Math.max(...ns) - Math.min(...ns) > 0.5) v.push(`${name}: the command beside it moved (${Math.min(...ns)}–${Math.max(...ns)} px)`);
  }
  if (back) {
    const last = fr[fr.length - 1];
    if (last.on || last.faces[onIdx].o > 0.05 || last.faces[offIdx].o < 0.95) v.push(`${name}: never settled back to "Copy" (${J(last)})`);
    else {
      const k = fr.findIndex((f) => f.on);
      const kOff = fr.findIndex((f, i) => i > k && !f.on);
      const held = kOff < 0 ? null : fr[kOff].t - fr[k].t;
      if (held == null || held < 900 || held > 1600) v.push(`${name}: "Copied" held ${held} ms (want ≈ 1200, the sidebar pill's)`);
      const backSwap = swap(fr.slice(Math.max(0, kOff)), offIdx, false, true);
      if (!backSwap?.mids) v.push(`${name}: "Copy" popped back — no in-between frame`);
    }
  }
  return v;
}
const brief = (fr, i) => fr.map((f) => (f.faces?.[i] ? f.faces[i].o.toFixed(2) : "-")).filter((x, k, a) => k === 0 || x !== a[k - 1]).slice(0, 14).join(" ");

const results = [];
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

// the cache fixtures: in the stack's own HOME (the backend sizes and clears ~/.cache/liascape/<dir>; the stack's
// XDG_CACHE_HOME is ~/.cache, so the player's caches sit there too). No lwe-shaders: its line must read "Empty".
const CACHE = path.join(E.HOME, ".cache", "liascape");
const CACHE_DIRS = { thumbs: "workshop_previews", "we-thumbs": "we_thumbs", clips: "video_clips", "scene-loudness": "scene-loudness", "media-art": "media-art", shaders: "lwe-shaders", logs: "" };
const CACHE_LABEL = { thumbs: "Card stills and GIF previews", "we-thumbs": "Workshop folder thumbnails", clips: "Video preview clips",
  "scene-loudness": "Scene sound measurements", "media-art": "Album art", shaders: "Scene shader cache", logs: "Logs" };
const FIX = [["thumbs", "probe-still.jpg", 16 << 20], ["thumbs", "probe-anim.gif", 8 << 20], ["we-thumbs", "probe-we.jpg", 3 << 20],
  ["clips", "probe-clip.mp4", 12 << 20], ["scene-loudness", "00000000000000aa.json", 2 << 20], ["media-art", "00000000000000cc", 5 << 20],
  ["logs", "probe.log", 1 << 20], ["logs", "probe.log.1", 1 << 20]];
// beside the caches: never cleared
const BYSTANDERS = ["probe-bystander.txt", "history-probe/h.json", "src/probe.c", "we-ref/probe.txt"];
function writeFixtures() {
  for (const [id, n, size] of FIX) { const d = path.join(CACHE, CACHE_DIRS[id]); fs.mkdirSync(d, { recursive: true }); fs.writeFileSync(path.join(d, n), Buffer.alloc(size, 7)); }
  for (const f of BYSTANDERS) { fs.mkdirSync(path.dirname(path.join(CACHE, f)), { recursive: true }); fs.writeFileSync(path.join(CACHE, f), "keep"); }
}
// what a clear of `id` would free now: the regular files directly in its folder, no writer's temporaries (AppOps.CacheFiles)
const BUSY = /\.(tmp\d*|part)$|\.tmp\.jpg$|\.src\.gif$/;
// the logs sit in the cache's root: only `*.log` / `*.log.<n>` count (AppOps IsLog)
const LOG_RE = /\.log(\.\d+)?$/;
const dirBytes = (id) => { const d = path.join(CACHE, CACHE_DIRS[id]); try { return fs.readdirSync(d, { withFileTypes: true }).filter((x) => x.isFile() && !BUSY.test(x.name) && (id !== "logs" || LOG_RE.test(x.name))).reduce((s, x) => s + fs.statSync(path.join(d, x.name)).size, 0); } catch { return 0; } };
// Settings.tsx fmtBytes / sizeText
const fmtBytes = (b) => b >= 2 ** 30 ? `${(b / 2 ** 30).toFixed(1)} GB` : b >= 2 ** 20 ? `${Math.round(b / 2 ** 20)} MB` : `${Math.max(1, Math.round(b / 1024))} KB`;
const sizeText = (b) => (b > 0 ? fmtBytes(b) : "Empty");
const LINE = (id) => `.settings [data-cache-line="${id}"]`;
// the words a line's size shows (the face not marked off), as the page reads it
const shownSize = (id) => js(`const f = document.querySelector('[data-cache-size="${id}"] > :not([data-off])'); return f ? f.textContent : null`);
// tick the lines `ids` and untick the rest, by clicking the lines' names (the whole line is the label)
async function setTicks(ids) {
  for (const id of Object.keys(CACHE_DIRS)) {
    const st = await js(`const l = document.querySelector(${J(LINE(id))}); if (!l) return null; const c = l.querySelector("input[type=checkbox]");
      if (c.checked === ${J(ids)}.includes(${J(id)})) return "ok"; return await window.__x.show(l.querySelector(".slabel-row"))`);
    if (st == null) throw new Error(`no line ${id}`);
    if (st !== "ok") { await clickAt(st.x, st.y); await sleep(120); }
  }
  const got = await js(`return [...document.querySelectorAll(".settings [data-cache-line] input:checked")].map((c) => c.closest("[data-cache-line]").dataset.cacheLine)`);
  if (J([...got].sort()) !== J([...ids].sort())) throw new Error(`ticked ${J(got)}, want ${J(ids)}`);
}
// per frame for at least `ms`: each line's two size faces (opacity, vertical offset, words) and the "Freed" note's opacity.
// It goes on (up to `cap`) until the clear answered — "Freed" fully shown — and every face is at rest for 8 frames: on a
// loaded box the clear can answer late, and a cell that moves on judges files the backend is still deleting while the
// next cell's fresh fixtures fall to this clear ("holds nothing before the clear").
const SIZE_SAMPLE = (ms, cap = ms + SAVE_MS) => `(() => new Promise((res) => { const out = []; const t0 = performance.now(); let rest = 0;
  const f = () => { const t = Math.round(performance.now() - t0), row = { t, lines: {} };
    for (const e of document.querySelectorAll("[data-cache-size]")) row.lines[e.dataset.cacheSize] = [...e.children].map((x) => { const cs = getComputedStyle(x);
      return { o: +(+cs.opacity).toFixed(3), ty: +new DOMMatrix(cs.transform).f.toFixed(2), tx: x.textContent, on: !x.hasAttribute("data-off") }; });
    const n = document.querySelector("[data-cache-freed]"); row.freed = n ? +(+getComputedStyle(n).opacity).toFixed(3) : null;
    const still = Object.values(row.lines).every((faces) => faces.every((x) => (x.o <= 0.02 || x.o >= 0.98) && Math.abs(x.ty) <= 0.3));
    rest = row.freed >= 0.98 && still ? rest + 1 : 0;
    out.push(row); if (t < ${ms} || (t < ${cap} && rest < 8)) requestAnimationFrame(f); else res(out); };
  requestAnimationFrame(f); }))()`;

app.whenReady().then(async () => {
  // The Library cards' stills, GIF previews and clips are made on request into the very folders the cache cells fill and
  // clear (workshop_previews, video_clips): one made for a card the page just reloaded can land after a clear, and the
  // line's "Empty" no longer matches the disk. No cell here looks at a card's picture, so the page never asks for one.
  session.defaultSession.webRequest.onBeforeRequest({ urls: ["*://127.0.0.1/still*", "*://127.0.0.1/anim*", "*://127.0.0.1/clip*"] },
    (d, cb) => cb({ cancel: !new URL(d.url).pathname.startsWith("/clip/") })); // /clip/sweep-hold goes through: it keeps cleared previews from being made again here
  win = new BrowserWindow({ show: true, width: 1400, height: 900, webPreferences: { backgroundThrottling: false } });
  rec.attach(win);
  win.focus();
  try {
    await setSettings({ SettingsLevel: "standard", Morphs: true, Glows: true });
    await load().catch((e) => console.log(`(the first load: ${e.message})`)); // a warm-up: each cell loads its own page

    await cell("rename:autoMute — the row is \"Mute when other apps play audio\" and still switches autoMute", async () => {
      const v = [];
      await setSettings({ SettingsLevel: "basic", AutoMute: false }); await load();
      if (await has("Mute when other audio plays")) v.push('the old label "Mute when other audio plays" is still a row');
      const r = await js(`const r = window.__x.row("Mute when other apps play audio"); if (!r) return null;
        return { section: r.closest(".ssection")?.querySelector("h3")?.textContent.trim(), box: !!r.querySelector("input[type=checkbox]"), toggle: r.hasAttribute("data-row-toggle"),
          hint: r.querySelector(".shint")?.textContent ?? "" }`);
      if (!r) return [...v, 'no row labelled "Mute when other apps play audio" at Basic'];
      if (!r.box || !r.toggle) v.push(`the row isn't a whole-row checkbox (${J(r)})`);
      if (!/^Auto-mute$/i.test(r.section ?? "")) v.push(`it sits in section ${J(r.section)}, want Auto-mute`);
      const p = await js(`return await window.__x.show(window.__x.row("Mute when other apps play audio").querySelector(".slabel"))`);
      await clickAt(p.x, p.y);
      if (!(await waitFor(async () => (await field("autoMute")) === true, SAVE_MS))) v.push(`a click on the row didn't save autoMute (${await field("autoMute")})`);
      await setSettings({ AutoMute: false, SettingsLevel: "standard" });
      return v;
    });

    for (const mode of ["on", "off", "reduced"]) {
      await cell(`copy:feedback:${mode} — Copy turns into "Copied", settles back, nothing beside it moves`, async () => {
        await setSettings({ SettingsLevel: "standard", Morphs: mode !== "off" }); await reducedMotion(mode === "reduced"); await load();
        try {
          const noMotion = await js(`return document.documentElement.classList.contains("no-motion")`);
          if (noMotion !== (mode !== "on")) return [`:root.no-motion is ${noMotion} under motion ${mode} — proved nothing`];
          const sel = '[data-copy="liascape next"]';
          if (!(await js(`return !!document.querySelector(${J(sel)})`))) return [`no Copy button for "liascape next" (${sel})`];
          const p = await js(`return await window.__x.show(document.querySelector(${J(sel)}))`);
          const rest = await js(`const b = document.querySelector(${J(sel)}); return [...b.querySelectorAll(".xfade > *")].filter((x) => +getComputedStyle(x).opacity > 0.5).map((x) => x.textContent.trim())`);
          if (J(rest) !== J(["Copy"])) return [`at rest it reads ${J(rest)}, want ["Copy"]`];
          const samp = js(`return await ${SAMPLE(sel, '.srow:has([data-copy="liascape next"]) code.kb', 1900)}`);
          await sleep(60); await clickAt(p.x, p.y);
          const fr = await samp;
          const v = judgeSwap(`motion ${mode}`, fr, mode);
          const words = fr.find((f) => f.on && f.faces[1].o >= 0.95);
          if (!words) v.push("no frame shows the \"Copied\" face fully");
          const label = await js(`return [...document.querySelectorAll(".srow")].find((r) => r.querySelector(${J(sel)}))?.querySelector(".slabel-row")?.textContent.trim()`);
          if (label !== "next") v.push(`the button sits in row ${J(label)}`);
          return v;
        } finally { await reducedMotion(false); await mv(5, 5); }
      });
    }
    await setSettings({ Morphs: true });

    await cell("copy:commands — a shortcut's Copy copies what it shows", async () => {
      const v = [];
      await setSettings({ SettingsLevel: "standard" }); await load();
      // the page's own writes too: a cross-check when the session's clipboard can't be read
      await js(`const w = navigator.clipboard.writeText.bind(navigator.clipboard); window.__wrote = [];
        navigator.clipboard.writeText = (t) => { window.__wrote.push(t); return w(t); }; return true`);
      const want = [
        ["volume-up shortcut", '[data-copy="liascape volume up"]', "liascape volume up"],
        ["toggle-loop-current shortcut", '[data-copy="liascape toggle-loop-current"]', "liascape toggle-loop-current"],
      ];
      for (const [what, sel, text] of want) {
        const p = await js(`return await window.__x.show(document.querySelector(${J(sel)}))`);
        if (!p) { v.push(`${what}: no Copy button (${sel})`); continue; }
        await clipboard.writeText("");
        await js(`window.__wrote.length = 0; return true`);
        await clickAt(p.x, p.y);
        await waitFor(async () => (await clipboard.readText()) !== "", 1500);
        const got = await clipboard.readText(), wrote = await js(`return window.__wrote.slice()`);
        if (got !== text) v.push(`${what}: the clipboard holds ${J(got.slice(0, 80))}${wrote.length ? ` (the page wrote ${J(wrote[0]?.slice(0, 80))})` : " (no write)"}, want ${J(text.slice(0, 80))}`);
        if (!(await js(`return document.querySelector(${J(sel)})?.hasAttribute("data-copied")`))) v.push(`${what}: the button didn't turn into "Copied"`);
      }
      return v;
    });

    // ---- "Start with your desktop" (views/Settings.tsx StartupRows, src/backend/Helpers/Autostart.cs). The stack's session
    // is none the backend knows (test-ui-matrix.sh unsets the desktop's variables: "unknown") and its launcher is fixed.
    const AD = path.join(E.XDG_CONFIG_HOME || path.join(E.HOME, ".config"), "autostart");
    const ENTRY = path.join(AD, "liascape.desktop");
    const AS_LINE = `${E.LIASCAPE_LAUNCHER || "/opt/liascape-matrix/bin/liascape"} restore`;
    const AS_ROW = "Start with your desktop";
    // GET /autostart answered in the page by `st` (the backend's other answers untouched), read again by a fresh Settings
    const AS_BASE = { enabled: true, state: "runs", reason: "", via: null, compositor: null, line: "liascape restore", configFile: null,
      entry: "none", entryPath: "/home/u/.config/autostart/liascape.desktop", exec: "/usr/bin/liascape restore", missing: null, error: null };
    async function stubAutostart(st) {
      await js(`window.__asStub = ${J({ ...AS_BASE, ...st })}; if (!window.__asWrapped) { window.__asWrapped = true; const of = window.fetch.bind(window);
        window.fetch = (u, o) => String(u).includes("/autostart") && window.__asStub
          ? Promise.resolve(new Response(JSON.stringify(window.__asStub), { status: 200, headers: { "Content-Type": "application/json" } })) : of(u, o); }
        await window.__x.tab("Library"); await window.__x.tab("Settings"); return true`);
      await waitFor(() => js(`return !!window.__x.row(${J(AS_ROW)})`), 5000);
      await sleep(400);
    }
    // the Startup section brought into view, as a capture rectangle inside the window
    const asRect = () => js(`const s = window.__x.row(${J(AS_ROW)}).closest(".ssection"); await window.__x.show(s); const b = s.getBoundingClientRect();
      const y = Math.max(0, Math.round(b.y)); return { x: Math.round(b.x), y, width: Math.round(b.width), height: Math.max(1, Math.min(Math.round(b.bottom), innerHeight) - y) }`);
    const asNote = () => js(`const n = document.querySelector("[data-autostart-note]"); if (!n) return null; const cs = getComputedStyle(n);
      return { key: n.dataset.autostartNote, tone: n.dataset.tone, text: n.querySelector(".as-note-text")?.textContent ?? "",
        line: n.querySelector("[data-autostart-line]")?.textContent ?? null, copy: !!n.querySelector("[data-copy]"), border: cs.borderTopColor,
        section: n.closest(".ssection")?.querySelector("h3")?.textContent.trim(), leaving: n.hasAttribute("data-leaving") }`);
    const asClickRow = async () => { const p = await js(`return await window.__x.show(window.__x.row(${J(AS_ROW)}).querySelector(".slabel"))`); await clickAt(p.x, p.y); };

    await cell("autostart:toggle — the Startup row at Basic writes Liascape's autostart entry and removes it, nothing else in the folder touched", async () => {
      const v = [];
      fs.mkdirSync(AD, { recursive: true });
      const decoy = path.join(AD, "other.desktop"), decoyText = "[Desktop Entry]\nType=Application\nName=Other\nExec=other\n";
      fs.writeFileSync(decoy, decoyText); fs.utimesSync(decoy, 1e9, 1e9);
      try { fs.unlinkSync(ENTRY); } catch { /* not there */ }
      try {
        await setSettings({ SettingsLevel: "basic", StartWithDesktop: false, Morphs: true }); await load();
        const r = await js(`const r = window.__x.row(${J(AS_ROW)}); if (!r) return null; const c = r.querySelector("input[type=checkbox]"), cs = c && getComputedStyle(c);
          return { section: r.closest(".ssection")?.querySelector("h3")?.textContent.trim(), tag: r.tagName, themed: cs ? cs.appearance === "none" && cs.width === "18px" : false,
            checked: c?.checked, hint: r.querySelector(".shint")?.textContent ?? "" }`);
        if (!r) return [`no "${AS_ROW}" row at Basic`];
        if (r.section !== "Startup") v.push(`the row sits in ${J(r.section)}, want Startup`);
        if (r.tag !== "LABEL" || !r.themed) v.push(`not a whole-row themed checkbox (${J(r)})`);
        if (r.checked) v.push("ticked with the setting off");
        if (await asNote()) v.push(`a note shows with it off: ${J(await asNote())}`);
        await asClickRow();
        if (!(await waitFor(async () => (await field("startWithDesktop")) === true, SAVE_MS))) v.push("a click on the row didn't save startWithDesktop");
        if (!(await waitFor(() => fs.existsSync(ENTRY), 5000))) v.push(`no ${ENTRY} after turning it on`);
        else {
          const t = fs.readFileSync(ENTRY, "utf8");
          if (!t.includes(`\nExec=${AS_LINE}\n`)) v.push(`the entry's Exec isn't ${J(AS_LINE)}: ${J(t)}`);
          if (!/^X-Liascape-Autostart=true$/m.test(t)) v.push("the entry lacks Liascape's marker");
        }
        // the stack's session is unknown: the note says so, with the line and its Copy
        if (!(await waitFor(async () => (await asNote())?.key === "unknown", 4000))) v.push(`no "unknown" note while on: ${J(await asNote())}`);
        else {
          const n = await asNote();
          if (n.line !== AS_LINE) v.push(`the note's line is ${J(n.line)}, want ${J(AS_LINE)}`);
          if (n.section !== "Startup") v.push(`the note sits in ${J(n.section)}`);
          const cp = await js(`return await window.__x.show(document.querySelector("[data-autostart-note] [data-copy]"))`);
          await clipboard.writeText("");
          await clickAt(cp.x, cp.y);
          await waitFor(async () => (await clipboard.readText()) !== "", 1500);
          if ((await clipboard.readText()) !== AS_LINE) v.push(`Copy put ${J(await clipboard.readText())} on the clipboard, want ${J(AS_LINE)}`);
          if ((await field("startWithDesktop")) !== true) v.push("the note's Copy toggled the setting");
        }
        await sleep(1500);
        await asClickRow();
        if (!(await waitFor(async () => (await field("startWithDesktop")) === false, SAVE_MS))) v.push("a second click didn't save it off");
        if (!(await waitFor(() => !fs.existsSync(ENTRY), 5000))) v.push("the entry stayed after turning it off");
        if (!(await waitFor(async () => !(await asNote()), 3000))) v.push(`the note stayed after turning it off: ${J(await asNote())}`);
        if (fs.readFileSync(decoy, "utf8") !== decoyText || Math.round(fs.statSync(decoy).mtimeMs) !== 1e12) v.push("other.desktop beside it changed");
        const left = fs.readdirSync(AD).sort();
        if (J(left) !== J(["other.desktop"])) v.push(`the folder holds ${J(left)}, want only other.desktop`);
      } finally {
        await setSettings({ StartWithDesktop: false, SettingsLevel: "standard" });
        try { fs.unlinkSync(decoy); } catch { /* gone */ }
      }
      return v;
    });

    await cell("autostart:notes — each case's note: the line and Copy where a compositor line is the way, none where autostart runs", async () => {
      const v = [];
      try {
        const CASES = [
          { name: "Hyprland without autostart", on: true, st: { state: "wontRun", compositor: "Hyprland", line: "exec-once = liascape restore" },
            key: "wontRun", tone: "warn", words: /Hyprland was started without anything that runs autostart entries.*Hyprland config/, line: "exec-once = liascape restore" },
          { name: "Sway without autostart", on: true, st: { state: "wontRun", compositor: "Sway", line: "exec liascape restore" },
            key: "wontRun", tone: "warn", words: /Sway was started/, line: "exec liascape restore" },
          { name: "already in the Hyprland config (off)", on: false, st: { state: "compositor", compositor: "Hyprland", configFile: "~/.config/hypr/autostart.conf", line: "exec-once = liascape restore" },
            key: "compositor", tone: "ok", words: /already starts Liascape \(~\/\.config\/hypr\/autostart\.conf\)/, line: null },
          { name: "a liascape.desktop of the user's", on: true, st: { state: "runs", entry: "foreign" },
            key: "foreign", tone: "warn", words: /liascape\.desktop is already there and isn't Liascape's/, line: null },
          { name: "no command", on: true, st: { state: "runs", exec: null, missing: "Liascape couldn't find its liascape command" },
            key: "missing", tone: "warn", words: /couldn't find its liascape command, so it can't add an autostart entry/, line: "liascape restore" },
          { name: "autostart runs (uwsm)", on: true, st: { state: "runs", via: "uwsm", entry: "ours" }, key: null },
          { name: "Hyprland without autostart, off", on: false, st: { state: "wontRun", compositor: "Hyprland", line: "exec-once = liascape restore" }, key: null },
        ];
        await setSettings({ SettingsLevel: "basic", Morphs: true }); await load();
        const C = (expr) => js(`const p = document.createElement("i"); p.style.color = ${J(expr)}; document.body.append(p); const c = getComputedStyle(p).color; p.remove(); return c`);
        for (const c of CASES) {
          await setSettings({ StartWithDesktop: c.on });
          await waitFor(async () => (await field("startWithDesktop")) === c.on, SAVE_MS);
          await load(); await stubAutostart(c.st);
          const n = await asNote();
          if (!c.key) { if (n) v.push(`${c.name}: a note shows (${J(n)}), want none`); continue; }
          if (!n) { v.push(`${c.name}: no note`); continue; }
          if (n.key !== c.key || n.tone !== c.tone) v.push(`${c.name}: note ${n.key}/${n.tone}, want ${c.key}/${c.tone}`);
          if (!c.words.test(n.text)) v.push(`${c.name}: its words ${J(n.text)} don't match ${c.words}`);
          if (n.line !== c.line) v.push(`${c.name}: line ${J(n.line)}, want ${J(c.line)}`);
          if (!!c.line !== n.copy) v.push(`${c.name}: Copy ${n.copy ? "shows" : "is missing"}`);
          const want = await C(c.tone === "ok" ? "color-mix(in srgb, var(--success) 50%, transparent)" : "color-mix(in srgb, var(--warn) 55%, transparent)");
          if (n.border !== want) v.push(`${c.name}: its edge is ${n.border}, want ${want} (the theme's ${c.tone === "ok" ? "--success" : "--warn"})`);
          if (/[—;·]/.test(n.text)) v.push(`${c.name}: an em dash, semicolon or · in ${J(n.text)}`);
          if ((c.key === "wontRun" && c.name.startsWith("Hyprland")) || c.key === "compositor") await shot(`autostart-${c.key}`, await asRect());
        }
      } finally { await setSettings({ StartWithDesktop: false, SettingsLevel: "standard" }); }
      return v;
    });

    // per frame: the note (opacity as seen, its box) and the section under Startup (its box), as motion-off.js records them
    const AS_SAMPLE = (ms) => MO.SAMPLE({ note: "[data-autostart-note]", next: "[data-probe-next]" }, ms);
    for (const mode of ["on", "off", "reduced"]) {
      await cell(`autostart:motion:${mode} — the note ${mode === "on" ? "rises in and fades out, the sections below glide" : "only fades, nothing moves"}`, async () => {
        const v = [];
        try {
          await setSettings({ SettingsLevel: "standard", StartWithDesktop: false, Morphs: mode !== "off" }); await reducedMotion(mode === "reduced"); await load();
          await stubAutostart({ state: "wontRun", compositor: "Hyprland", line: "exec-once = liascape restore" });
          const noMotion = await js(`return document.documentElement.classList.contains("no-motion")`);
          if (noMotion !== (mode !== "on")) return [`:root.no-motion is ${noMotion} under motion ${mode} — proved nothing`];
          const marked = await js(`const s = window.__x.row(${J(AS_ROW)}).closest(".ssection"), n = s.nextElementSibling; if (!n) return false; n.setAttribute("data-probe-next", ""); return true`);
          if (!marked) return ["no section under Startup — proved nothing"];
          // in: a click on the row
          const p = await js(`return await window.__x.show(window.__x.row(${J(AS_ROW)}).querySelector(".slabel"))`);
          await mv(5, 5, 200);
          const sIn = js(`return await ${AS_SAMPLE(1100)}`);
          await sleep(60); await clickAt(p.x, p.y);
          if (mode === "on") { await sleep(90); await shot("autostart-in-mid"); }
          const fin = await sIn;
          // out: a second click
          await sleep(500);
          await shot(`autostart-shown-${mode}`);
          const sOut = js(`return await ${AS_SAMPLE(1300)}`);
          await sleep(60); await clickAt(p.x, p.y);
          if (mode === "on") { await sleep(110); await shot("autostart-out-mid"); }
          const fout = await sOut;
          const ys = (fr) => fr.filter((f) => f[1] != null).map((f) => f[3]);
          const between = (arr, a, b) => arr.filter((y) => y > Math.min(a, b) + 0.75 && y < Math.max(a, b) - 0.75).length;
          const nIn = fin.next.filter((f) => f[1] != null), nOut = fout.next.filter((f) => f[1] != null);
          if (!nIn.length || !nOut.length) return ["the section under Startup wasn't on screen — proved nothing"];
          const y0 = nIn[0][3], y1 = nIn[nIn.length - 1][3], y2 = nOut[nOut.length - 1][3];
          if (!(y1 > y0 + 10)) v.push(`the section below didn't make room for the note (${y0} → ${y1}) — proved nothing`);
          if (Math.abs(y2 - y0) > 0.75) v.push(`the section below didn't come back (${y0} → ${y2})`);
          if (mode === "on") {
            v.push(...MO.judge("the note in", fin.note, { appear: true, still: false, maxMs: 600 }).filter((x) => !/took/.test(x)));
            const rising = fin.note.filter((f, i, a) => f[1] != null && f[1] > 0.05 && f[1] < 0.95 && a.at(-1)[1] != null && Math.abs(f[3] - a.at(-1)[3]) > 0.75).length;
            if (rising < 2) v.push(`motion on: the note didn't rise in (${rising} frames mid-rise)`);
            if (between(ys(fin.next), y0, y1) < 2) v.push(`motion on: the section below jumped down (${between(ys(fin.next), y0, y1)} frames between, ${MO.brief(fin.next)})`);
            v.push(...MO.judge("the note out", fout.note, { leave: true, still: false, maxMs: 600 }).filter((x) => !/took/.test(x)));
            if (between(ys(fout.next), y1, y2) < 2) v.push(`motion on: the section below jumped back up (${between(ys(fout.next), y1, y2)} frames between)`);
          } else {
            v.push(...MO.judge(`motion ${mode}, the note in`, fin.note, { appear: true }));
            v.push(...MO.judge(`motion ${mode}, the note out`, fout.note, { leave: true }));
            if (between(ys(fin.next), y0, y1) || between(ys(fout.next), y1, y2)) v.push(`motion ${mode}: the section below glided (it takes its place at once)`);
          }
        } finally { await reducedMotion(false); await setSettings({ StartWithDesktop: false, Morphs: true, SettingsLevel: "standard" }); }
        return v;
      });
    }

    await cell("autostart:look — the note's glyph glows still (none under no-glow), bg-live, its Copy glows on hover; pictures", async () => {
      const v = [];
      try {
        await setSettings({ SettingsLevel: "standard", StartWithDesktop: true, Morphs: true }); await load();
        await stubAutostart({ state: "wontRun", compositor: "Hyprland", line: "exec-once = liascape restore" });
        if ((await asNote())?.key !== "wontRun") return [`no wontRun note: ${J(await asNote())}`];
        const cp = await js(`return await window.__x.show(document.querySelector("[data-autostart-note] [data-copy]"))`);
        const rect = await js(`const b = document.querySelector("[data-autostart-note]").closest(".ssection").getBoundingClientRect();
          return { x: Math.round(b.x), y: Math.max(0, Math.round(b.y)), width: Math.round(b.width), height: Math.round(Math.min(b.height, innerHeight - Math.max(0, b.y))) }`);
        const ico = () => js(`return getComputedStyle(document.querySelector("[data-autostart-note] .as-note-ico > svg")).filter`);
        const copy = () => js(`return getComputedStyle(document.querySelector("[data-autostart-note] [data-copy]")).boxShadow`);
        const lit = (sh) => !!sh && sh !== "none" && sh.split(/,(?![^(]*\))/).some((part) => {
          const m = /rgba?\(([^)]*)\)/.exec(part); if (!m) return false; const c = m[1].split(",").map(Number); return c.length < 4 || c[3] > 0; });
        await mv(5, 5, 300);
        if (!/drop-shadow/.test(await ico())) v.push(`the glyph doesn't glow (${await ico()})`);
        const anims = await js(`return document.querySelector("[data-autostart-note] .as-note-ico").getAnimations({ subtree: true }).length`);
        if (anims) v.push(`the status glyph moves (${anims} animations)`);
        await shot("autostart-look", rect);
        await mv(cp.x, cp.y, 400);
        if (!lit(await copy())) v.push(`its Copy doesn't glow hovered (${await copy()})`);
        await shot("autostart-look-hover", rect);
        await js(`document.documentElement.classList.add("no-glow"); return true`); await sleep(300);
        if ((await ico()) !== "none") v.push(`no-glow: the glyph still glows (${await ico()})`);
        if (lit(await copy())) v.push(`no-glow: its Copy still glows (${await copy()})`);
        await shot("autostart-look-noglow", rect);
        await js(`document.documentElement.classList.remove("no-glow"); document.documentElement.classList.add("bg-live"); return true`); await sleep(300);
        const bg = await js(`return getComputedStyle(document.querySelector("[data-autostart-note]")).backgroundColor`);
        const a = /\/\s*([0-9.]+)\s*\)$/.exec(bg)?.[1] ?? /rgba\([^)]*,\s*([0-9.]+)\)/.exec(bg)?.[1] ?? 1;
        if (!(+a < 1)) v.push(`bg-live: the note's fill ${bg} is opaque (want --tr-strong translucency)`);
        await shot("autostart-look-bglive", rect);
        await js(`document.documentElement.classList.remove("bg-live"); return true`);
        await mv(5, 5, 200);
      } finally { await setSettings({ StartWithDesktop: false, SettingsLevel: "standard" }); }
      return v;
    });

    // ---- "Show a tray icon" (views/Settings.tsx StartupRows, src/backend/Helpers/TrayHelper.cs). The stack's backend has no
    // session bus (test-ui-matrix.sh), so no tray starts: the row's look and its save are what's checked here; the tray
    // itself, started and stopped by the setting: scripts/test-tray.sh.
    const TRAY_ROW = "Show a tray icon";
    const trayRow = () => js(`const r = window.__x.row(${J(TRAY_ROW)}); if (!r) return null; const c = r.querySelector("input[type=checkbox]"), cs = c && getComputedStyle(c);
      const rows = [...r.closest(".ssection").querySelectorAll(".srow")].map((x) => window.__x.label(x));
      return { section: r.closest(".ssection")?.querySelector("h3")?.textContent.trim(), tag: r.tagName, themed: cs ? cs.appearance === "none" && cs.width === "18px" : false,
        checked: c?.checked, hint: r.querySelector(".shint")?.textContent ?? "", rows }`);
    const trayClick = async () => { const p = await js(`return await window.__x.show(window.__x.row(${J(TRAY_ROW)}).querySelector(".slabel"))`); await clickAt(p.x, p.y); };

    await cell("tray:toggle — the Startup row at Basic, on by default, a click saves showTrayIcon off and on", async () => {
      const v = [];
      try {
        await setSettings({ SettingsLevel: "basic" });
        // nothing saved: settings.json without the key reads as on (AppSettings.ShowTrayIcon = true)
        const sp = path.join(E.XDG_CONFIG_HOME || path.join(E.HOME, ".config"), "liascape", "settings.json");
        const saved = JSON.parse(fs.readFileSync(sp, "utf8")); delete saved.ShowTrayIcon; fs.writeFileSync(sp, JSON.stringify(saved));
        await load();
        const r = await trayRow();
        if (!r) return [`no "${TRAY_ROW}" row at Basic`];
        if (r.section !== "Startup") v.push(`the row sits in ${J(r.section)}, want Startup`);
        if (r.tag !== "LABEL" || !r.themed) v.push(`not a whole-row themed checkbox (${J(r)})`);
        if (!r.checked) v.push("unticked with nothing saved (on by default)");
        if (!r.hint) v.push("no hint under the row");
        const i = r.rows.indexOf(TRAY_ROW);
        if (i < 1 || r.rows[i - 1] !== AS_ROW) v.push(`not right under "${AS_ROW}": ${J(r.rows)}`);
        const other = await field("startWithDesktop");
        await trayClick();
        if (!(await waitFor(async () => (await field("showTrayIcon")) === false, SAVE_MS))) v.push("a click on the row didn't save showTrayIcon off");
        if ((await trayRow())?.checked) v.push("still ticked after the click");
        if ((await field("startWithDesktop")) !== other) v.push("the tray row's click changed Start with your desktop");
        await trayClick();
        if (!(await waitFor(async () => (await field("showTrayIcon")) === true, SAVE_MS))) v.push("a second click didn't save it on");
        if ((await field("startWithDesktop")) !== other) v.push("the tray row changed Start with your desktop");
      } finally { await setSettings({ ShowTrayIcon: true, SettingsLevel: "standard" }); }
      return v;
    });

    await cell("tray:look — the row's checkbox ticked and hovered: its glow (none under no-glow), bg-live; pictures", async () => {
      const v = [];
      try {
        await setSettings({ SettingsLevel: "standard", ShowTrayIcon: true }); await load();
        if (!(await trayRow())?.checked) return ["the row isn't ticked with the setting on — proved nothing"];
        const p = await js(`return await window.__x.show(window.__x.row(${J(TRAY_ROW)}).querySelector("input[type=checkbox]"))`);
        const rect = await js(`const b = window.__x.row(${J(TRAY_ROW)}).closest(".ssection").getBoundingClientRect();
          return { x: Math.round(b.x), y: Math.max(0, Math.round(b.y)), width: Math.round(b.width), height: Math.round(Math.min(b.height, innerHeight - Math.max(0, b.y))) }`);
        const box = () => js(`const c = getComputedStyle(window.__x.row(${J(TRAY_ROW)}).querySelector("input[type=checkbox]")); return { bg: c.backgroundColor, shadow: c.boxShadow }`);
        const lit = (sh) => !!sh && sh !== "none" && sh.split(/,(?![^(]*\))/).some((part) => {
          const m = /rgba?\(([^)]*)\)/.exec(part); if (!m) return false; const c = m[1].split(",").map(Number); return c.length < 4 || c[3] > 0; });
        await mv(5, 5, 300);
        const still = await box();
        if (/rgba\(0, 0, 0, 0\)|transparent/.test(still.bg)) v.push(`ticked, the box has no fill (${J(still)})`);
        await shot("tray-look", rect);
        await mv(p.x, p.y, 400);
        if (!lit((await box()).shadow)) v.push(`hovered, the box doesn't glow (${J(await box())})`);
        await shot("tray-look-hover", rect);
        await js(`document.documentElement.classList.add("no-glow"); return true`); await sleep(300);
        if (lit((await box()).shadow)) v.push(`no-glow: the box still glows (${J(await box())})`);
        await shot("tray-look-noglow", rect);
        await js(`document.documentElement.classList.remove("no-glow"); document.documentElement.classList.add("bg-live"); return true`); await sleep(300);
        await shot("tray-look-bglive", rect);
        await js(`document.documentElement.classList.remove("bg-live"); return true`);
        await mv(5, 5, 200);
      } finally { await setSettings({ SettingsLevel: "standard" }); }
      return v;
    });

    // Browse sources: a switch per source (AppSettings.SourcesOn, only the flips saved), Browse following it at once
    const SOURCES = ["MotionBgs", "Moewalls", "Desktophut", "Wallpaper Engine (Local)", "Wallpaper Engine (Workshop)", "Wallhaven"];
    const srcRows = () => js(`const sec = document.querySelector('.settings [data-section="sources"]'); if (!sec) return null;
      return { title: sec.querySelector("h3")?.textContent.trim(), rows: [...sec.querySelectorAll(".srow")].map((r) => { const c = r.querySelector("input[type=checkbox]"), cs = c && getComputedStyle(c);
        return { label: window.__x.label(r), tag: r.tagName, themed: cs ? cs.appearance === "none" && cs.width === "18px" : false, checked: c?.checked,
          reset: !!r.querySelector(".s-reset"), hint: r.querySelector(".shint")?.textContent ?? "" }; }) }`);
    const srcRow = async (label) => (await srcRows())?.rows.find((r) => r.label === label);
    const srcClick = async (label, what = ".slabel") => {
      const p = await js(`const r = [...document.querySelectorAll('.settings [data-section="sources"] .srow')].find((x) => window.__x.label(x) === ${J(label)});
        return await window.__x.show(r?.querySelector(${J(what)}))`);
      if (!p) throw new Error(`no ${what} on the "${label}" source row`);
      await clickAt(p.x, p.y);
    };
    // Browse's Sources section (its filter column, opened by openCol): the rows shown (not one still leaving) and the ticked ones
    const pills = () => js(`const rows = [...document.querySelectorAll(".wf-col:not(.closing) [data-wf-source]:not([data-leaving])")];
      return { all: rows.map((r) => r.dataset.wfSource), on: rows.filter((r) => r.classList.contains("inc")).map((r) => r.dataset.wfSource) }`);
    const openCol = () => js(`const t = document.querySelector('[data-wf-toggle][data-wf-page="browse"]'); if (t && t.getAttribute("aria-expanded") !== "true") t.click();
      for (let i = 0; i < 40 && !document.querySelector(".wf-col:not(.closing) [data-wf-source]"); i++) await window.__x.sleep(50); return true`);
    const sameJ = (a, b) => J(Object.entries(a ?? {}).sort()) === J(Object.entries(b ?? {}).sort());
    // the page's own reads of /sources and whether it loaded again (a marker set on the window survives no reload)
    const watchPage = () => js(`window.__srcMark = 1; window.__sourcesRead = 0; const of = window.fetch.bind(window);
      window.fetch = (u, o) => { if (/\\/sources(\\?|$)/.test(String(u))) window.__sourcesRead++; return of(u, o); }; return true`);
    const pageState = () => js(`return { mark: window.__srcMark === 1, sourcesRead: window.__sourcesRead }`);

    await cell("sources:rows — Browse sources: one whole-row themed checkbox per source, all on with nothing saved; a click saves only that flip, the reset takes it back; pictures", async () => {
      const v = [];
      try {
        await setSettings({ SettingsLevel: "basic", SourcesOn: {}, AutoAddWeWallpapersToLibrary: true });
        await load();
        const s = await srcRows();
        if (!s) return ["no Browse sources section at Basic"];
        if (s.title !== "Browse sources") v.push(`the section is titled ${J(s.title)}`);
        if (J(s.rows.map((r) => r.label)) !== J(SOURCES)) v.push(`rows ${J(s.rows.map((r) => r.label))}, want one per source in Sources order ${J(SOURCES)}`);
        for (const r of s.rows) {
          if (r.tag !== "LABEL" || !r.themed) v.push(`"${r.label}" isn't a whole-row themed checkbox (${J(r)})`);
          if (!r.checked) v.push(`"${r.label}" unticked with nothing saved (every source here needs no setup: on)`);
          if (r.reset) v.push(`"${r.label}" shows a reset with nothing saved`);
        }
        // the WE folder is out of Browse while its wallpapers import by themselves: its row says so, the switch still on
        const local = s.rows.find((r) => r.label === "Wallpaper Engine (Local)");
        if (!local?.hint) v.push("the WE folder's row has no hint while auto-import hides it from Browse");
        if (s.rows.filter((r) => r.hint).length !== 1) v.push(`hints on rows other than the WE folder's: ${J(s.rows.filter((r) => r.hint).map((r) => r.label))}`);
        // the section in view first, measured again before each picture (a row's click scrolls it): a box below the
        // window's edge has no size
        await js(`document.querySelector('.settings [data-section="sources"]').scrollIntoView({ block: "center" }); await window.__x.sleep(500); return true`);
        const rectOf = () => js(`const b = document.querySelector('.settings [data-section="sources"]').getBoundingClientRect();
          return { x: Math.round(b.x), y: Math.max(0, Math.round(b.y)), width: Math.round(b.width), height: Math.round(Math.min(b.height, innerHeight - Math.max(0, b.y))) }`);
        await mv(5, 5, 300);
        let rect = await rectOf();
        await shot("sources-rows", rect);
        await srcClick("Moewalls");
        if (!(await waitFor(async () => sameJ(await field("sourcesOn"), { Moewalls: false }), SAVE_MS))) v.push(`the click saved sourcesOn ${J(await field("sourcesOn"))}, want only {"Moewalls":false}`);
        const off = await srcRow("Moewalls");
        if (off?.checked) v.push("Moewalls still ticked after the click");
        if (!off?.reset) v.push("no reset on the switched-off row");
        const p = await js(`const r = [...document.querySelectorAll('.settings [data-section="sources"] .srow')].find((x) => window.__x.label(x) === "Desktophut");
          return await window.__x.show(r.querySelector("input[type=checkbox]"))`);
        await mv(p.x, p.y, 400);
        rect = await rectOf();
        await shot("sources-rows-off-hover", rect);
        await js(`document.documentElement.classList.add("no-glow"); return true`); await sleep(300);
        await shot("sources-rows-noglow", rect);
        await js(`document.documentElement.classList.remove("no-glow"); document.documentElement.classList.add("bg-live"); return true`); await sleep(300);
        await shot("sources-rows-bglive", rect);
        await js(`document.documentElement.classList.remove("bg-live"); return true`);
        await mv(5, 5, 200);
        await srcClick("Moewalls", ".s-reset");
        if (!(await waitFor(async () => sameJ(await field("sourcesOn"), {}), SAVE_MS))) v.push(`the reset left sourcesOn ${J(await field("sourcesOn"))}, want none saved`);
        if (!(await srcRow("Moewalls"))?.checked) v.push("Moewalls unticked after its reset");
      } finally { await setSettings({ SourcesOn: {}, SettingsLevel: "standard" }); }
      return v;
    });

    await cell("sources:live — a source switched off leaves Browse's Sources section at once (its own Settings row, or a save from outside while Browse shows); no ticked source left, Browse ticks the first still on; one switched back on comes back with its tick; no reload, no /sources read", async () => {
      const v = [];
      try {
        await setSettings({ SettingsLevel: "standard", SourcesOn: {}, AutoAddWeWallpapersToLibrary: true });
        await load();
        await watchPage();
        await js(`await window.__x.tab("Browse"); return true`); await openCol();
        await js(`return await ${BS.only(J("Moewalls"))}`);
        if (!(await waitFor(async () => J((await pills()).on) === J(["Moewalls"]), 3000))) return [`Moewalls never became Browse's only source (${J(await pills())}) — proved nothing`];
        // the page's own switch: Settings' row, then straight back to Browse (before the save lands: nothing waits on it)
        await js(`await window.__x.tab("Settings"); return true`);
        await srcClick("Moewalls");
        await js(`[...document.querySelectorAll(".tab")].find((t) => t.textContent.trim() === "Browse")?.click(); return true`);
        await sleep(150);
        let p = await pills();
        if (p.all.includes("Moewalls")) v.push(`Moewalls still a Sources row right after its switch went off (${J(p)})`);
        if (J(p.on) !== J(["MotionBgs"])) v.push(`Browse ticks ${J(p.on)} after its only source went off, want the first still on, MotionBgs`);
        if (!(await waitFor(async () => sameJ(await field("sourcesOn"), { Moewalls: false }), SAVE_MS))) v.push(`saved sourcesOn ${J(await field("sourcesOn"))}`);
        // from outside (a save another page or a script makes) while Browse shows: its pill goes and Browse moves on
        await setSettings({ SourcesOn: { Moewalls: false, MotionBgs: false } });
        if (!(await waitFor(async () => { const q = await pills(); return !q.all.includes("MotionBgs") && J(q.on) === J(["Desktophut"]); }, 3000)))
          v.push(`a save from outside: Browse shows ${J(await pills())}, want MotionBgs gone and Desktophut ticked`);
        await setSettings({ SourcesOn: {} });
        if (!(await waitFor(async () => { const q = await pills(); return q.all.includes("MotionBgs") && q.all.includes("Moewalls"); }, 3000)))
          v.push(`switched back on, their rows don't come back: ${J(await pills())}`);
        p = await pills();
        if (!["Desktophut", "Moewalls", "MotionBgs"].every((n) => p.on.includes(n))) v.push(`switched back on: ticked ${J(p.on)}, want Desktophut kept and Moewalls, MotionBgs back with their ticks`);
        const st = await pageState();
        if (!st.mark) v.push("the page loaded again");
        if (st.sourcesRead) v.push(`the page read /sources ${st.sourcesRead}× for a switch (the store's settings decide)`);
      } finally { await setSettings({ SourcesOn: {} }); }
      return v;
    });

    await cell("sources:none — every source switched off: Browse says so in place of the grid, Open Settings leads to the rows; one switched back on fills it again; picture", async () => {
      const v = [];
      try {
        await setSettings({ SettingsLevel: "standard", SourcesOn: {}, AutoAddWeWallpapersToLibrary: true });
        await load();
        await js(`await window.__x.tab("Browse"); return true`); await openCol();
        if (!(await waitFor(async () => (await pills()).all.length > 0, 3000))) return ["Browse shows no Sources row with every source on — proved nothing"];
        await setSettings({ SourcesOn: Object.fromEntries(SOURCES.map((n) => [n, false])) });
        const none = () => js(`const n = document.querySelector('[data-wf-none="browse-noSource"]');
          return { shown: !!n && n.getClientRects().length > 0, text: n?.textContent ?? "", pills: document.querySelectorAll("[data-wf-source]:not([data-leaving])").length,
            cards: document.querySelectorAll(".br-scroll .grid > *").length, empties: [...document.querySelectorAll("[data-wf-none]")].map((x) => x.dataset.wfNone),
            refresh: !!document.querySelector('.topbar [aria-label="Refresh"]') }`);
        if (!(await waitFor(async () => (await none()).shown, 3000))) return [`no empty state with every source off (${J(await none())})`];
        await sleep(500);
        const n = await none();
        if (!/switched off/i.test(n.text)) v.push(`the empty state reads ${J(n.text)}`);
        if (n.pills) v.push(`${n.pills} Sources rows with every source off`);
        if (n.refresh) v.push("a Refresh with nothing to refresh");
        if (n.cards) v.push(`${n.cards} cards or placeholders under the empty state`);
        if (n.empties.length !== 1) v.push(`more than one empty state: ${J(n.empties)}`);
        await shot("sources-none", { x: 0, y: 0, width: 1280, height: 600 });
        await js(`document.querySelector('[data-wf-none="browse-noSource"] button')?.click(); return true`);
        if (!(await waitFor(() => js(`const s = document.querySelector('.settings [data-section="sources"]'); if (!s) return false;
          const r = s.getBoundingClientRect(); return r.top >= 0 && r.top < innerHeight / 2`), 4000))) v.push("Open Settings didn't bring the Browse sources rows into view");
        await setSettings({ SourcesOn: { Desktophut: true, ...Object.fromEntries(SOURCES.filter((x) => x !== "Desktophut").map((x) => [x, false])) } });
        await sleep(300);
        await js(`await window.__x.tab("Browse"); return true`); await openCol();
        if (!(await waitFor(async () => { const q = await pills(); return J(q.all) === J(["Desktophut"]) && J(q.on) === J(["Desktophut"]); }, 3000)))
          v.push(`one switched back on: Browse shows ${J(await pills())}, want Desktophut alone and shown`);
        if ((await none()).shown) v.push("the empty state stays with a source back on");
      } finally { await setSettings({ SourcesOn: {} }); }
      return v;
    });

    await cell("settings:sceneFps — one Scene frame rate for every screen, there while scenes play", async () => {
      const v = [];
      const row = () => js(`const r = window.__x.row("Scene frame rate"); return r ? r.querySelector("input.num")?.value ?? "no field" : null`);
      await setSettings({ SettingsLevel: "standard", AllowScenes: false, SceneFps: 15 });
      try {
        await load();
        if ((await row()) !== null) v.push("the row shows with Play scenes off");
        await setSettings({ AllowScenes: true });
        await load();
        if ((await row()) !== "15") return [...v, `the row shows ${J(await row())}, want 15`];
        if (await js(`return /Scene monitors/.test(document.querySelector(".settings").textContent)`)) v.push("the list of scene monitors is still there");
        const p = await js(`return await window.__x.show(window.__x.row("Scene frame rate").querySelector("input.num"))`);
        await clickAt(p.x, p.y);
        await js(`const i = window.__x.row("Scene frame rate").querySelector("input.num"); i.select(); document.execCommand("insertText", false, "48"); i.blur(); return 1`);
        if (!(await waitFor(async () => (await field("sceneFps")) === 48, SAVE_MS))) v.push(`/settings holds sceneFps ${J(await field("sceneFps"))}, want 48`);
        await setSettings({ SettingsLevel: "basic" }); await load();
        if ((await row()) !== null) v.push("Basic shows it (a standard row)");
      } finally {
        await setSettings({ SceneFps: 15, AllowScenes: false, SettingsLevel: "standard" });
      }
      return v;
    });

    await cell("hint:transition — the Transition style hint says what the chosen style does; no Pre-measure scenes row", async () => {
      const v = [];
      const want = { reveal: /Reveal: the old one holds its last frame/, frozen: /Frozen: both hold still/, "full-live": /Full-live: both keep playing/ };
      for (const [m, re] of Object.entries(want)) {
        await setSettings({ SettingsLevel: "expert", TransitionMethod: m }); await load();
        const h = await js(`return window.__x.row("Transition style")?.querySelector(".shint")?.textContent ?? null`);
        if (!re.test(h ?? "")) v.push(`${m}: the hint reads ${J(h)}`);
        for (const [o, ro] of Object.entries(want)) if (o !== m && ro.test(h ?? "")) v.push(`${m}: the hint also explains ${o}`);
      }
      await setSettings({ NormalizeAudio: true }); await load();
      if (await has("Pre-measure scenes")) v.push("a Pre-measure scenes row is still there (imports and syncs measure scenes by themselves)");
      await setSettings({ TransitionMethod: "reveal", NormalizeAudio: false, SettingsLevel: "standard" });
      return v;
    });

    // --- the rotation's h/m/s fields (components/PlayTimeInput.tsx): `grp` = the group's selector in the page
    const hmsOf = (grp) => js(`return [...(${grp})?.querySelectorAll("input") ?? []].map((x) => +x.value)`);
    // set field `i` (0 h, 1 m, 2 s) of a group as typing does, unfocused (a complete value commits at once); `blur` =
    // focus then leaves the group
    const setHms = (grp, i, v, blur = false) => js(`const g = ${grp}; const el = g.querySelectorAll("input")[${i}];
      Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value").set.call(el, String(${v})); el.dispatchEvent(new Event("input", { bubbles: true }));
      await window.__x.sleep(120); ${blur ? 'el.dispatchEvent(new FocusEvent("focusout", { bubbles: true })); await window.__x.sleep(120);' : ""} return true`);
    const blurHms = (grp) => js(`const el = (${grp}).querySelector("input"); el.dispatchEvent(new FocusEvent("focusout", { bubbles: true })); await window.__x.sleep(150); return true`);
    const psOf = async () => (await http("GET", "/playlist/state")).json?.settings ?? {};
    for (const where of ["global", "playlist"]) {
      await cell(`playtime:maxFloor:${where} — the maximum is 0 or at least the minimum; a raised minimum carries it up`, async () => {
        const v = [];
        const G = where === "global";
        const MIN = G ? `window.__x.row("Minimum play time")?.querySelector(".hms")` : `document.querySelectorAll(".pl-modal .hms")[0]`;
        const MAX = G ? `window.__x.row("Maximum play time")?.querySelector(".hms")` : `document.querySelectorAll(".pl-modal .hms")[1]`;
        const EVERY = G ? `window.__x.row("Switch every")?.querySelector(".hms")` : MIN;
        const saved = async () => { if (G) { const st = (await http("GET", "/settings")).json ?? {}; return [st.globalSwitchWhenVideoEnds, st.globalIntervalSeconds, st.globalMaxPlaySeconds]; }
          const ps = await psOf(); return [ps.switchWhenVideoEnds, ps.intervalSeconds, ps.maxPlaySeconds]; };
        const settle = (want) => waitFor(async () => J(await saved()) === J(want), SAVE_MS);
        const advance = (on) => G ? js(`const c = window.__x.row("Switch when video ends")?.querySelector("input"); if (c.checked !== ${on}) c.click(); await window.__x.sleep(400); return true`)
          : js(`const c = [...document.querySelectorAll(".pl-modal label.ck")].find((l) => l.textContent.trim().startsWith("Switch when video ends"))?.querySelector("input"); if (c.checked !== ${on}) c.click(); await window.__x.sleep(400); return true`);
        const ps0 = (await http("GET", "/playlist/state")).json;
        const g0 = { GlobalSwitchWhenVideoEnds: await field("globalSwitchWhenVideoEnds"), GlobalIntervalSeconds: await field("globalIntervalSeconds"), GlobalMaxPlaySeconds: await field("globalMaxPlaySeconds") };
        try {
          if (G) await setSettings({ SettingsLevel: "standard", GlobalSwitchWhenVideoEnds: true, GlobalIntervalSeconds: 600, GlobalMaxPlaySeconds: 0 });
          else await http("POST", "/playlist/state", { settings: { overrideGlobalSettings: true, switchWhenVideoEnds: true, intervalSeconds: 600, maxPlaySeconds: 0 } });
          await load();
          if (!G) await js(`await window.__x.tab("Library"); document.querySelector('button[title="Playlist settings"]').click(); await window.__x.sleep(600); return true`);
          if (J(await hmsOf(MIN)) !== J([0, 10, 0]) || J(await hmsOf(MAX)) !== J([0, 0, 0])) return [`setup: minimum ${J(await hmsOf(MIN))} / maximum ${J(await hmsOf(MAX))}, want 0:10:00 / off — proved nothing`];
          // 5 min typed under the 10 min minimum: shown, not saved; leaving the fields saves the minimum
          await setHms(MAX, 1, 5); await sleep(600);
          if (J(await hmsOf(MAX)) !== J([0, 5, 0])) v.push(`typing 5 m into the maximum shows ${J(await hmsOf(MAX))}, want the draft [0,5,0]`);
          if (J(await saved()) !== J([true, 600, 0])) v.push(`a 5 min maximum under the 10 min minimum was saved: ${J(await saved())}`);
          await blurHms(MAX);
          if (!(await settle([true, 600, 600]))) v.push(`leaving the 5 min draft saved ${J(await saved())}, want the maximum raised to the minimum (600)`);
          if (J(await hmsOf(MAX)) !== J([0, 10, 0])) v.push(`after leaving, the maximum shows ${J(await hmsOf(MAX))}, want [0,10,0]`);
          // over the minimum: saved as typed; 0 = off is allowed
          await setHms(MAX, 1, 15);
          if (!(await settle([true, 600, 900]))) v.push(`a 15 min maximum saved ${J(await saved())}, want 900`);
          await setHms(MAX, 1, 0);
          if (!(await settle([true, 600, 0]))) v.push(`a 0 maximum (off) saved ${J(await saved())}, want 0`);
          if (!(await js(`return !!(${MAX})?.querySelector(".playtime-zero")`))) v.push("a 0 maximum doesn't say \"off\"");
          await setHms(MAX, 1, 15); await settle([true, 600, 900]);
          // the minimum raised past the maximum: the maximum follows at once, on screen and saved
          await setHms(MIN, 1, 20);
          const at = await hmsOf(MAX);
          if (J(at) !== J([0, 20, 0])) v.push(`the minimum raised to 20 m: the maximum shows ${J(at)} at once, want [0,20,0]`);
          if (!(await settle([true, 1200, 1200]))) v.push(`the minimum raised to 20 m saved ${J(await saved())}, want [true,1200,1200]`);
          // lowered again: the maximum stays where it was carried
          await setHms(MIN, 1, 5);
          if (!(await settle([true, 300, 1200]))) v.push(`the minimum lowered to 5 m saved ${J(await saved())}, want the maximum kept at 1200`);
          if (J(await hmsOf(MAX)) !== J([0, 20, 0])) v.push(`after lowering the minimum the maximum shows ${J(await hmsOf(MAX))}, want [0,20,0]`);
          // "Switch when video ends" off: the field is "Switch every" (no minimum), a longer one leaves the maximum alone…
          await advance(false);
          await setHms(EVERY, 1, 30);
          if (!(await settle([false, 1800, 1200]))) v.push(`advance-on-end off, "Switch every" 30 m saved ${J(await saved())}, want [false,1800,1200]`);
          // …until advance-on-end turns on and the 30 m becomes the minimum
          await advance(true);
          if (J(await hmsOf(MAX)) !== J([0, 30, 0])) v.push(`advance-on-end back on: the maximum shows ${J(await hmsOf(MAX))}, want [0,30,0] (the 30 m minimum)`);
          if (!(await settle([true, 1800, 1800]))) v.push(`advance-on-end back on saved ${J(await saved())}, want [true,1800,1800]`);
        } finally {
          if (G) await setSettings(g0);
          else { await js(`[...document.querySelectorAll(".pl-modal button")].find((b) => b.textContent.trim() === "Close")?.click(); return true`); await sleep(300);
            await http("POST", "/playlist/state", { settings: ps0?.settings ?? { overrideGlobalSettings: false, switchWhenVideoEnds: true, intervalSeconds: 0, maxPlaySeconds: 0 } }); }
        }
        return v;
      });
    }

    // the maximum's steppers, keys and wheel (and the minimum's) stop where the maximum would go under the minimum: what the fields
    // show is what is saved, a draft is only ever typed; a step up from "off" lands on the minimum
    for (const where of ["global", "playlist"]) {
      await cell(`playtime:maxSteps:${where} — the maximum's −, keys and wheel never go under the minimum; shown = saved`, async () => {
        const v = [];
        const G = where === "global";
        const MIN = G ? `window.__x.row("Minimum play time")?.querySelector(".hms")` : `document.querySelectorAll(".pl-modal .hms")[0]`;
        const MAX = G ? `window.__x.row("Maximum play time")?.querySelector(".hms")` : `document.querySelectorAll(".pl-modal .hms")[1]`;
        const saved = async () => { if (G) { const st = (await http("GET", "/settings")).json ?? {}; return [st.globalSwitchWhenVideoEnds, st.globalIntervalSeconds, st.globalMaxPlaySeconds]; }
          const ps = await psOf(); return [ps.switchWhenVideoEnds, ps.intervalSeconds, ps.maxPlaySeconds]; };
        const secs = (a) => a[0] * 3600 + a[1] * 60 + a[2];
        const ps0 = (await http("GET", "/playlist/state")).json;
        const g0 = { GlobalSwitchWhenVideoEnds: await field("globalSwitchWhenVideoEnds"), GlobalIntervalSeconds: await field("globalIntervalSeconds"), GlobalMaxPlaySeconds: await field("globalMaxPlaySeconds") };
        // what the fields show is what lands in the file, and the maximum is 0 or at least the minimum, after every step
        const agree = async (what) => {
          const shownMax = secs(await hmsOf(MAX)), shownMin = secs(await hmsOf(MIN));
          if (!(await waitFor(async () => { const [, mn, mx] = await saved(); return mn === shownMin && mx === shownMax; }, 4000)))
            v.push(`${what}: the fields show min ${shownMin} s / max ${shownMax} s, saved ${J(await saved())}`);
          if (shownMax !== 0 && shownMax < shownMin) v.push(`${what}: the maximum shows ${shownMax} s under the minimum ${shownMin} s`);
        };
        const btn = (grp, i, dir) => js(`const b = (${grp}).querySelectorAll(".num-step")[${i}].querySelector('[data-step="${dir}"]'); return await window.__x.show(b)`);
        const press = async (grp, i, dir, what) => { const p = await btn(grp, i, dir); await clickAt(p.x, p.y); await sleep(450); await agree(what); };
        try {
          if (G) await setSettings({ SettingsLevel: "standard", GlobalSwitchWhenVideoEnds: true, GlobalIntervalSeconds: 8, GlobalMaxPlaySeconds: 10 });
          else await http("POST", "/playlist/state", { settings: { overrideGlobalSettings: true, switchWhenVideoEnds: true, intervalSeconds: 8, maxPlaySeconds: 10 } });
          await load();
          if (!G) await js(`await window.__x.tab("Library"); document.querySelector('button[title="Playlist settings"]').click(); await window.__x.sleep(600); return true`);
          if (J(await hmsOf(MIN)) !== J([0, 0, 8]) || J(await hmsOf(MAX)) !== J([0, 0, 10])) return [`setup: minimum ${J(await hmsOf(MIN))} / maximum ${J(await hmsOf(MAX))}, want 0:00:08 / 0:00:10 — proved nothing`];
          // − on the maximum's seconds, nothing focused: 9, 8, then it stays at the minimum
          await press(MAX, 2, -1, "− 10 → 9");
          await press(MAX, 2, -1, "− 9 → 8");
          for (let i = 0; i < 2; i++) await press(MAX, 2, -1, "− at the minimum");
          if (J(await hmsOf(MAX)) !== J([0, 0, 8])) v.push(`− past the minimum: the maximum shows ${J(await hmsOf(MAX))}, want it stopped at [0,0,8]`);
          // the keys (focus in the seconds field): up moves it, down stops at the minimum
          const f = await js(`return await window.__x.show((${MAX}).querySelectorAll("input")[2])`);
          await clickAt(f.x, f.y); await sleep(200);
          const key = async (k) => { send({ type: "keyDown", keyCode: k }); send({ type: "keyUp", keyCode: k }); await sleep(450); };
          await key("Up"); await key("Up"); await agree("keys up");
          const up = secs(await hmsOf(MAX));
          if (up !== 10) v.push(`two ↑ from the minimum: the maximum shows ${up} s, want 10 (vacuous: the keys moved nothing)`);
          for (let i = 0; i < 4; i++) { await key("Down"); await agree(`key ↓ #${i + 1}`); }
          if (J(await hmsOf(MAX)) !== J([0, 0, 8])) v.push(`↓ past the minimum: the maximum shows ${J(await hmsOf(MAX))}, want it stopped at [0,0,8]`);
          // the wheel over the focused field, both ways
          const wheel = async (dy) => { send({ type: "mouseWheel", x: Math.round(f.x), y: Math.round(f.y), deltaX: 0, deltaY: dy, canScroll: true }); await sleep(450); };
          await wheel(-120);
          const upDy = secs(await hmsOf(MAX)) > 8 ? -120 : 120; // which way is "up" depends on the platform's wheel sign
          if (upDy === 120) { await wheel(120); if (secs(await hmsOf(MAX)) <= 8) v.push("the wheel moved the maximum neither way — proved nothing"); }
          await agree("wheel up");
          for (const dy of [upDy, -upDy, -upDy, -upDy, -upDy, upDy, -upDy, -upDy, -upDy, -upDy, -upDy]) { await wheel(dy); await agree(`wheel ${dy === upDy ? "up" : "down"}`); }
          if (J(await hmsOf(MAX)) !== J([0, 0, 8])) v.push(`after the wheel's notches down the maximum shows ${J(await hmsOf(MAX))}, want it stopped at [0,0,8]`);
          // a step up from "off" lands on the minimum, not 1 s
          await setHms(MAX, 2, 0); await sleep(600);
          if (J(await saved()) !== J([true, 8, 0])) v.push(`typing 0 s saved ${J(await saved())}, want the maximum off (0)`);
          await press(MAX, 2, 1, "+ from off");
          if (J(await hmsOf(MAX)) !== J([0, 0, 8])) v.push(`+ from off: the maximum shows ${J(await hmsOf(MAX))}, want [0,0,8] (the minimum)`);
          // the minimum's own + carries a maximum at it up, on screen and saved
          await press(MIN, 2, 1, "minimum +");
          if (J(await hmsOf(MIN)) !== J([0, 0, 9]) || J(await hmsOf(MAX)) !== J([0, 0, 9])) v.push(`minimum + : minimum ${J(await hmsOf(MIN))} / maximum ${J(await hmsOf(MAX))}, want both [0,0,9]`);
        } finally {
          if (G) await setSettings(g0);
          else { await js(`[...document.querySelectorAll(".pl-modal button")].find((b) => b.textContent.trim() === "Close")?.click(); return true`); await sleep(300);
            await http("POST", "/playlist/state", { settings: ps0?.settings ?? { overrideGlobalSettings: false, switchWhenVideoEnds: true, intervalSeconds: 0, maxPlaySeconds: 0 } }); }
        }
        return v;
      });
    }

    await cell("loudness:target — the Loudness target reaches 0 LUFS: typed 0 saves, + at 0 is off, more than 0 and under -70 clamp", async () => {
      const v = [];
      const IN = `window.__x.row("Loudness target")?.querySelector("input")`;
      const typed = (n) => js(`const el = ${IN}; Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value").set.call(el, String(${n})); el.dispatchEvent(new Event("input", { bubbles: true })); await window.__x.sleep(150); return +el.value`);
      try {
        await setSettings({ SettingsLevel: "advanced", NormalizeAudio: true, NoAudio: false, NormalizeTargetLufs: -14 }); await load();
        if (!(await js(`return !!${IN}`))) return ["no Loudness target row with normalization on — proved nothing"];
        if ((await typed(0)) !== 0) v.push("typing 0 doesn't show 0");
        if (!(await waitFor(async () => (await field("normalizeTargetLufs")) === 0, SAVE_MS))) v.push(`0 saved as ${await field("normalizeTargetLufs")}`);
        const plus = await js(`return !!${IN}?.closest(".num-step")?.querySelector('[data-step="1"]')?.disabled`);
        if (!plus) v.push("at 0 the + button isn't disabled (nothing is louder than 0)");
        if ((await typed(5)) !== 0) v.push("typing 5 isn't clamped to 0");
        if ((await typed(-100)) !== -70) v.push("typing -100 isn't clamped to -70");
        if (!(await waitFor(async () => (await field("normalizeTargetLufs")) === -70, SAVE_MS))) v.push(`-100 saved as ${await field("normalizeTargetLufs")}, want -70`);
      } finally { await setSettings({ NormalizeAudio: false, NormalizeTargetLufs: -14 }); }
      return v;
    });

    await cell("playtime:scenesFloor — \"Switch scenes and pictures after\" is never 0 (a draft in the page, 1 s from the API)", async () => {
      const v = [];
      const AFTER = `window.__x.row("Switch scenes and pictures after")?.querySelector(".hms")`;
      const after = async () => (await http("GET", "/settings")).json?.globalSwitchScenesAfterSeconds;
      try {
        await setSettings({ SettingsLevel: "standard", GlobalSwitchWhenVideoEnds: true, GlobalSeparateSceneTiming: true, GlobalSwitchScenesAfterSeconds: 1800 }); await load();
        if (J(await hmsOf(AFTER)) !== J([0, 30, 0])) return [`setup: the row shows ${J(await hmsOf(AFTER))}, want [0,30,0] — proved nothing`];
        await setHms(AFTER, 1, 0); await sleep(600);
        if (J(await hmsOf(AFTER)) !== J([0, 0, 0])) v.push(`zeroing the minutes shows ${J(await hmsOf(AFTER))}, want the draft [0,0,0]`);
        if ((await after()) !== 1800) v.push(`an all-zero entry was saved: ${await after()}`);
        await blurHms(AFTER);
        if (J(await hmsOf(AFTER)) !== J([0, 30, 0])) v.push(`leaving the all-zero draft shows ${J(await hmsOf(AFTER))}, want the saved [0,30,0] back`);
        if ((await after()) !== 1800) v.push(`leaving the all-zero draft saved ${await after()}, want 1800 kept`);
        await setSettings({ GlobalSwitchScenesAfterSeconds: 0 });
        if ((await after()) !== 1) v.push(`the API's 0 saved as ${await after()}, want 1 (the floor)`);
        await load();
        if (J(await hmsOf(AFTER)) !== J([0, 0, 1])) v.push(`after the API's 0 the row shows ${J(await hmsOf(AFTER))}, want [0,0,1]`);
      } finally { await setSettings({ GlobalSwitchScenesAfterSeconds: 1800 }); }
      return v;
    });

    await cell("copy:sidebarPill — the Library sidebar's Workshop ID pill (the same hooks/useCopied.ts) still flips to \"Copied\" and back", async () => {
      const v = [];
      await setSettings({ SettingsLevel: "standard" }); await load();
      await js(`await window.__x.tab("Library"); await window.__x.sleep(600); return true`);
      const PILL = ".side-panel:not(.closing) [data-side-row=workshop-id]";
      // the face it shows: both faces stay in the pill (one grid cell, so its width never changes), the other one aria-hidden
      const SHOWN = `${PILL} .xfade > :not([data-off])`;
      const id = await js(`for (const c of document.querySelectorAll(".card.lib")) {
          c.querySelector(".thumb-wrap")?.dispatchEvent(new MouseEvent("contextmenu", { bubbles: true, cancelable: true, clientX: 5, clientY: 5 }));
          for (let i = 0; i < 20 && !document.querySelector(${J(PILL)}); i++) await window.__x.sleep(100);
          const p = document.querySelector(${J(SHOWN)}); if (p) return p.textContent.trim();
        } return null`);
      if (!id) return ["no Library item with a Workshop ID pill — proved nothing"];
      await sleep(600);
      const p = await js(`const r = document.querySelector(${J(PILL)}).getBoundingClientRect(); return { x: r.x + r.width / 2, y: r.y + r.height / 2 }`);
      await clipboard.writeText("");
      await clickAt(p.x, p.y);
      const t0 = Date.now();
      if (!(await waitFor(() => js(`return document.querySelector(${J(SHOWN)})?.textContent.trim() === "Copied"`), 600, 30))) v.push(`the pill never read "Copied" (${await js(`return document.querySelector(${J(SHOWN)})?.textContent.trim()`)})`);
      if (!(await waitFor(() => js(`return document.querySelector(${J(SHOWN)})?.textContent.trim() === ${J(id)}`), 2500, 50))) v.push("the pill never went back to its ID");
      else if (Date.now() - t0 < 900) v.push(`"Copied" held only ${Date.now() - t0} ms (want ≈ 1200)`);
      const got = await clipboard.readText();
      if (got !== id) v.push(`the clipboard holds ${J(got)}, want ${J(id)}`);
      await js(`document.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true })); return true`);
      return v;
    });

    await cell("copy:look — hover glow, no-glow, bg-live, green \"Copied\"; pictures", async () => {
      const v = [];
      await setSettings({ SettingsLevel: "expert" }); await load();
      const C = (expr) => js(`const p = document.createElement("i"); p.style.color = ${J(expr)}; document.body.append(p); const c = getComputedStyle(p).color; p.remove(); return c`);
      const lit = (sh) => !!sh && sh !== "none" && sh.split(/,(?![^(]*\))/).some((part) => {
        const m = /rgba?\(([^)]*)\)/.exec(part); if (!m) return false; const c = m[1].split(",").map(Number); return c.length < 4 || c[3] > 0; });
      const sel = '[data-copy="liascape next"]';
      const read = () => js(`const b = document.querySelector(${J(sel)}), cs = getComputedStyle(b); return { shadow: cs.boxShadow, bg: cs.backgroundColor, color: cs.color }`);
      const p = await js(`return await window.__x.show(document.querySelector(${J(sel)}))`);
      const row = await js(`const r = [...document.querySelectorAll(".srow")].find((r) => r.querySelector(${J(sel)})).getBoundingClientRect(); return { x: Math.round(r.x) - 8, y: Math.round(r.y) - 8, width: Math.round(r.width) + 16, height: Math.round(r.height) + 16 }`);
      await mv(5, 5, 300);
      await shot("copy-rest", row);
      if (lit((await read()).shadow)) v.push(`at rest it glows (${(await read()).shadow})`);
      await mv(p.x, p.y, 400);
      if (!lit((await read()).shadow)) v.push(`hovered, no glow (${(await read()).shadow})`);
      await shot("copy-hover", row);
      await js(`document.documentElement.classList.add("no-glow"); return true`); await sleep(300);
      if (lit((await read()).shadow)) v.push(`no-glow: still glowing (${(await read()).shadow})`);
      await shot("copy-hover-noglow", row);
      await js(`document.documentElement.classList.remove("no-glow"); document.documentElement.classList.add("bg-live"); return true`); await sleep(300);
      const bl = await read(), a = /\/\s*([0-9.]+)\s*\)$/.exec(bl.bg)?.[1] ?? /rgba\([^)]*,\s*([0-9.]+)\)/.exec(bl.bg)?.[1] ?? 1;
      if (!(+a < 1)) v.push(`bg-live: the fill ${bl.bg} is opaque (want --tr translucency)`);
      await js(`document.documentElement.classList.remove("bg-live"); return true`); await sleep(200);
      await clickAt(p.x, p.y); await sleep(70); await shot("copy-mid", row);
      await sleep(450);
      const done = await read();
      if (done.color !== await C("var(--success)")) v.push(`"Copied" is ${done.color}, want --success ${await C("var(--success)")}`);
      await shot("copy-done", row);
      await mv(5, 5, 1500);
      await mv(5, 5);
      await setSettings({ SettingsLevel: "standard" });
      return v;
    });

    await cell("bg:onePoll — the live background behind Settings reads /current one at a time while the backend is slow", async () => {
      await setSettings({ SettingsLevel: "standard" }); await load();
      if (!(await js(`return !!document.querySelector("video.settings-bg")`))) return ["no live background behind Settings — proved nothing"];
      // every /current answer is held 7 s once its headers arrive (a backend that answers late), and the reads open at
      // once are counted from the page's own requests
      const wr = session.defaultSession.webRequest, f = { urls: ["*://127.0.0.1/current*"] }, open = new Set(), held = new Set();
      let most = 0, asked = 0;
      wr.onSendHeaders(f, (d) => { open.add(d.id); asked++; most = Math.max(most, open.size); });
      wr.onCompleted(f, (d) => open.delete(d.id)); wr.onErrorOccurred(f, (d) => open.delete(d.id));
      wr.onHeadersReceived(f, (d, cb) => { const go = () => { held.delete(go); clearTimeout(t); cb({}); }, t = setTimeout(go, 7000); held.add(go); });
      let after;
      try {
        await sleep(7500);
        for (const go of [...held]) go();
        const n = asked; after = await waitFor(() => asked > n, SAVE_MS, 50);
      } finally { wr.onSendHeaders(f, null); wr.onCompleted(f, null); wr.onErrorOccurred(f, null); wr.onHeadersReceived(f, null); for (const go of [...held]) go(); }
      const v = [];
      if (!asked) return ["the background never read /current in 7.5 s — proved nothing"];
      if (most > 1) v.push(`${most} /current reads open at once while each answer took 7 s (one at a time: the page has 6 connections to the API)`);
      if (!after) v.push("no fresh /current read once the slow one answered (a sync asked meanwhile is owed)");
      return v;
    });

    await cell("vram:stopShows — \"Stopped scene shows\" sits under the cap, a Last frame / Nothing switch that saves sceneVramStopShows", async () => {
      const v = [];
      const eng = (await http("GET", "/player-engine")).json;
      if (eng?.available !== true) return [`the stack's liascape-player isn't available (${J(eng?.reason)}) — proved nothing`];
      const ROW = "Stopped scene shows";
      await setSettings({ SettingsLevel: "expert", LimitVramPerScene: false, SceneVramStopShows: "last_frame" });
      try {
        await load();
        if (!(await has("Cap each scene's video memory"))) return ['no "Cap each scene\'s video memory" row at Expert — proved nothing'];
        if (await has(ROW)) v.push(`the cap off: "${ROW}" shows (it means nothing then)`);
        await setSettings({ LimitVramPerScene: true }); await load();
        const r = await js(`const r = window.__x.row(${J(ROW)}); if (!r) return null;
          const rows = [...document.querySelectorAll(".settings .srow")].map((x) => window.__x.label(x));
          const seg = r.querySelector(".sctl > .seg.row");
          return { after: rows[rows.indexOf(${J(ROW)}) - 1], seg: !!seg, opts: [...(seg?.querySelectorAll(".seg-opt") ?? [])].map((b) => b.textContent.trim()),
            on: seg?.querySelector('[aria-checked="true"]')?.textContent.trim(), native: !!r.querySelector("select"), hint: r.querySelector(".shint")?.textContent ?? "" }`);
        if (!r) return [...v, `the cap on: no "${ROW}" row`];
        if (r.after !== "Video memory cap (MiB)") v.push(`"${ROW}" follows ${J(r.after)}, want "Video memory cap (MiB)"`);
        if (!r.seg || r.native) v.push(`"${ROW}" isn't the shared Segmented switch (${J(r)})`);
        if (J(r.opts) !== J(["Last frame", "Nothing"])) v.push(`options ${J(r.opts)}, want ["Last frame","Nothing"]`);
        if (r.on !== "Last frame") v.push(`the default shows ${J(r.on)} chosen, want "Last frame"`);
        if (/—|;|·/.test(r.hint)) v.push(`the hint breaks the Settings words (em dash, semicolon or ·): ${J(r.hint)}`);
        const p = await js(`return await window.__x.show([...window.__x.row(${J(ROW)}).querySelectorAll(".seg-opt")].find((b) => b.textContent.trim() === "Nothing"))`);
        await clickAt(p.x, p.y);
        if (!(await waitFor(async () => (await field("sceneVramStopShows")) === "nothing", SAVE_MS))) v.push(`a click on Nothing didn't save sceneVramStopShows (${await field("sceneVramStopShows")})`);
        const on = await js(`return window.__x.row(${J(ROW)})?.querySelector('.seg-opt[aria-checked="true"]')?.textContent.trim()`);
        if (on !== "Nothing") v.push(`after the click the switch shows ${J(on)} chosen`);
        await setSettings({ SettingsLevel: "advanced" }); await load();
        if (await has(ROW)) v.push(`Advanced: "${ROW}" shows (it's an Expert row)`);
        if ((await field("sceneVramStopShows")) !== "nothing") v.push(`hiding the row changed the saved value: ${await field("sceneVramStopShows")}`);
      } finally {
        await setSettings({ SettingsLevel: "standard", LimitVramPerScene: false, SceneVramStopShows: "last_frame" });
      }
      return v;
    });

    // switcher:background — "Quick switcher background" (Settings.tsx, read live by `liascape switcher` through
    // switcher-list's look): the shared Segmented switch Blur / Dim / Wallpaper under "Wallpaper behind every tab", and the
    // two sliders, each off while its mode isn't picked (nothing appears or leaves as the choice changes)
    await cell("switcher:background — a Blur / Dim / Wallpaper switch and its two sliders save switcherBackground, switcherBlurPx, switcherDim; bg-live; pictures", async () => {
      const v = [];
      const ROW = "Quick switcher background", BLUR = "Switcher blur", DIM = "Switcher dim";
      await setSettings({ SettingsLevel: "standard", SwitcherBackground: "blur", SwitcherBlurPx: 30, SwitcherDim: 60 });
      try {
        await load();
        const read = () => js(`const r = window.__x.row(${J(ROW)}); if (!r) return null;
          const rows = [...document.querySelectorAll(".settings .srow")].map((x) => window.__x.label(x));
          const seg = r.querySelector(".sctl > .seg.row");
          const range = (l) => window.__x.row(l)?.querySelector("input[type=range]");
          return { after: rows[rows.indexOf(${J(ROW)}) - 1], next: rows.slice(rows.indexOf(${J(ROW)}) + 1, rows.indexOf(${J(ROW)}) + 3),
            seg: !!seg, opts: [...(seg?.querySelectorAll(".seg-opt") ?? [])].map((b) => b.textContent.trim()),
            on: seg?.querySelector('[aria-checked="true"]')?.textContent.trim(), native: !!r.querySelector("select"),
            blurOff: range(${J(BLUR)})?.disabled, dimOff: range(${J(DIM)})?.disabled, blurV: range(${J(BLUR)})?.value,
            hints: [${J(ROW)}, ${J(BLUR)}, ${J(DIM)}].map((l) => window.__x.row(l)?.querySelector(".shint")?.textContent ?? "") }`);
        const r = await read();
        if (!r) return [`no "${ROW}" row at Standard`];
        if (r.after !== "Wallpaper behind every tab") v.push(`"${ROW}" follows ${J(r.after)}, want "Wallpaper behind every tab"`);
        if (J(r.next) !== J([BLUR, DIM])) v.push(`after it ${J(r.next)}, want ${J([BLUR, DIM])}`);
        if (!r.seg || r.native) v.push(`"${ROW}" isn't the shared Segmented switch (${J(r)})`);
        if (J(r.opts) !== J(["Blur", "Dim", "Wallpaper"])) v.push(`options ${J(r.opts)}, want ["Blur","Dim","Wallpaper"]`);
        if (r.on !== "Blur" || r.blurOff !== false || r.dimOff !== true || r.blurV !== "30")
          v.push(`the default: ${J(r.on)} chosen, blur slider off ${r.blurOff} (${r.blurV}), dim slider off ${r.dimOff}; want Blur, the blur slider on at 30, the dim one off`);
        if (r.hints.some((h) => /—|;|·/.test(h))) v.push(`a hint breaks the Settings words (em dash, semicolon or ·): ${J(r.hints)}`);
        // on screen first, measured again before each picture (a click on a choice scrolls it to the middle): capturePage
        // refuses a rect outside the window (UnknownVizError)
        const rect = async () => { await js(`return await window.__x.show(window.__x.row(${J(BLUR)}))`); return js(`const b = window.__x.row(${J(ROW)}).getBoundingClientRect(), e = window.__x.row(${J(DIM)}).getBoundingClientRect();
          const y = Math.max(0, Math.round(b.y) - 4);
          return { x: Math.round(b.x), y, width: Math.round(b.width), height: Math.round(Math.min(e.bottom + 4, innerHeight) - y) }`); };
        await shot("switcher-bg", await rect());
        const pick = async (label) => {
          const p = await js(`return await window.__x.show([...window.__x.row(${J(ROW)}).querySelectorAll(".seg-opt")].find((b) => b.textContent.trim() === ${J(label)}))`);
          await clickAt(p.x, p.y);
        };
        await pick("Dim");
        if (!(await waitFor(async () => (await field("switcherBackground")) === "dim", SAVE_MS))) v.push(`a click on Dim didn't save switcherBackground (${await field("switcherBackground")})`);
        const d = await read();
        if (d.on !== "Dim" || d.blurOff !== true || d.dimOff !== false) v.push(`after Dim: ${J(d.on)} chosen, blur slider off ${d.blurOff}, dim slider off ${d.dimOff}; want the dim one on alone`);
        await js(`const el = window.__x.row(${J(DIM)}).querySelector("input[type=range]");
          Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value").set.call(el, "35"); el.dispatchEvent(new Event("input", { bubbles: true })); return true`);
        if (!(await waitFor(async () => (await field("switcherDim")) === 35, SAVE_MS))) v.push(`the dim slider at 35 didn't save switcherDim (${await field("switcherDim")})`);
        const hint = await js(`return window.__x.row(${J(DIM)}).querySelector(".shint")?.textContent`);
        if (hint !== "35%") v.push(`the dim row's hint reads ${J(hint)}, want "35%"`);
        await shot("switcher-bg-dim", await rect());
        await pick("Wallpaper");
        if (!(await waitFor(async () => (await field("switcherBackground")) === "wallpaper", SAVE_MS))) v.push(`a click on Wallpaper didn't save switcherBackground (${await field("switcherBackground")})`);
        const w = await read();
        if (w.blurOff !== true || w.dimOff !== true) v.push(`Wallpaper: a slider still on (blur off ${w.blurOff}, dim off ${w.dimOff})`);
        // bg-live: the rows take their section's look, no fill of their own (the pointer off them first: the click on
        // Wallpaper leaves it on the row, whose hover fill isn't the bg-live look)
        await mv(5, 5, 300);
        await js(`document.documentElement.classList.add("bg-live"); return true`); await sleep(300);
        const fill = await js(`return [${J(ROW)}, ${J(BLUR)}, ${J(DIM)}].map((l) => getComputedStyle(window.__x.row(l)).backgroundColor)`);
        const clear = (c) => c === "transparent" || /^rgba\(0, 0, 0, 0\)$/.test(c) || /\/ 0\)$/.test(c);
        if (!fill.every(clear)) v.push(`bg-live: a row has a fill of its own (want all three transparent): ${J(fill)}`);
        await shot("switcher-bg-bglive", await rect());
        await js(`document.documentElement.classList.remove("bg-live"); return true`);
      } finally {
        await setSettings({ SettingsLevel: "standard", SwitcherBackground: "blur", SwitcherBlurPx: 30, SwitcherDim: 60 });
      }
      return v;
    });

    // vram:capMax — the per-scene video memory cap can't go above the card (Settings.tsx VramCapNote, PlayerStatus.VramStatus,
    // LiascapePlayerMedia.GpuProps). The stack's player measures a fake card of 8192 MiB (test-ui-matrix.sh vram.json).
    // One `get` on the stack's player socket (null: no player answering)
    const playerGet = (prop) => new Promise((res) => {
      const sk = net.createConnection(E.LIASCAPE_PLAYER_SOCKET ?? "/nonexistent"); let buf = "";
      const done = (x) => { sk.destroy(); res(x); };
      sk.setTimeout(2000, () => done(null)); sk.on("error", () => done(null)); sk.setEncoding("utf8");
      sk.on("connect", () => sk.write(J({ id: 1, cmd: "get", args: { path: prop } }) + "\n"));
      sk.on("data", (d) => { buf += d; const i = buf.indexOf("\n"); if (i < 0) return;
        try { const m = JSON.parse(buf.slice(0, i)); done(m.ok ? m.result?.value : null); } catch { done(null); } });
    });
    const VC_CAP = "Video memory cap (MiB)";
    const capRead = () => js(`const r = window.__x.row(${J(VC_CAP)}), i = r?.querySelector("input.num"), n = document.querySelector("[data-vram-cap-note]");
      return r && { max: i?.max, value: i?.value, note: n?.textContent ?? null, noteColor: n ? getComputedStyle(n).color : null }`);
    // a stubbed card total on the page's /player-engine reads (undefined = the backend's own answer), answered `delay` ms late,
    // then a fresh mount of the tab (Settings reads the status on mount)
    const stubTotal = async (t, delay = 0) => {
      await js(`window.__vramStub = ${t === undefined ? "undefined" : J(t)}; window.__vramDelay = ${delay};
        if (!window.__vramWrapped) { window.__vramWrapped = true; const of = window.fetch.bind(window);
        window.fetch = (u, o) => !String(u).includes("/player-engine") || window.__vramStub === undefined ? of(u, o)
          : new Promise((r) => setTimeout(r, window.__vramDelay)).then(() => of(u, o)).then((r) => r.json())
            .then((j) => new Response(JSON.stringify({ ...j, vram: { ...(j.vram ?? {}), total_mib: window.__vramStub } }), { headers: { "Content-Type": "application/json" } })); } return true`);
      await js(`await window.__x.tab("Library"); await window.__x.tab("Settings"); return true`);
      await waitFor(async () => (await capRead())?.max != null, 8000);
    };
    const VC_IN = `window.__x.row(${J(VC_CAP)})?.querySelector("input.num")`;
    const vcTyped = (n) => js(`const el = ${VC_IN}; Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value").set.call(el, String(${n})); el.dispatchEvent(new Event("input", { bubbles: true })); return true`);
    const VC_SAMPLE = (ms) => MO.SAMPLE({ note: "[data-vram-cap-note]" }, ms);
    for (const mode of ["on", "off", "reduced"]) {
      await cell(`vram:capMax:${mode} — the video memory cap's max is the card's VRAM, a larger saved cap holds at it on the field and the player, with a line`, async () => {
        const v = [];
        const eng = (await http("GET", "/player-engine")).json;
        if (eng?.available !== true) return [`the stack's liascape-player isn't available (${J(eng?.reason)}) — proved nothing`];
        if (eng?.vram?.total_mib !== 8192) v.push(`/player-engine vram.total_mib ${J(eng?.vram?.total_mib)}, want the stack's fake card total 8192`);
        try {
          await setSettings({ SettingsLevel: "advanced", LimitVramPerScene: true, SceneVramLimitMib: 20000, Morphs: mode !== "off" });
          await reducedMotion(mode === "reduced");
          // the guard is the playing wallpaper's: something plays
          if ((await playerGet("player.scene_vram_limit_mib")) == null) {
            const vid = ((await http("GET", "/library")).json ?? []).find((i) => !i.isScene && /\.(mp4|webm|mkv)$/i.test(i.videoPath ?? ""));
            if (vid) await http("POST", "/apply", { path: vid.videoPath });
            await waitFor(async () => (await playerGet("player.scene_vram_limit_mib")) != null, 15000, 200);
          }
          await load();
          const noMotion = await js(`return document.documentElement.classList.contains("no-motion")`);
          if (noMotion !== (mode !== "on")) return [`:root.no-motion is ${noMotion} under motion ${mode} — proved nothing`];
          await waitFor(async () => (await capRead())?.note != null, 8000);
          const a = await capRead();
          if (!a) return [...v, `no "${VC_CAP}" row with the cap on at Advanced — proved nothing`];
          if (a.max !== "8192") v.push(`the field's max is ${J(a.max)}, want the card's 8192`);
          if (a.value !== "8192") v.push(`a saved 20000 shows as ${J(a.value)}, want 8192 (the card's total)`);
          if (!a.note || !/8192/.test(a.note) || !/20000/.test(a.note)) v.push(`no line saying why the saved 20000 counts as 8192 (${J(a.note)})`);
          if (a.note && /—|;|·/.test(a.note)) v.push(`the line breaks the Settings words (em dash, semicolon or ·): ${J(a.note)}`);
          const sub = await js(`const d = document.createElement("p"); d.style.color = "var(--subtext)"; document.body.append(d); const c = getComputedStyle(d).color; d.remove(); return c`);
          if (a.noteColor !== sub) v.push(`the line's colour ${a.noteColor} isn't the theme's --subtext ${sub}`);
          const n = await js(`return await window.__x.show(document.querySelector("[data-vram-cap-note]"))`);
          if (n) await shot(`vram-cap-${mode}`, { x: 0, y: Math.max(0, Math.round(n.t) - 120), width: 1100, height: 200 });
          if ((await field("sceneVramLimitMib")) !== 20000) v.push(`the saved cap became ${await field("sceneVramLimitMib")} (the setting keeps 20000)`);
          if (!(await waitFor(async () => (await playerGet("player.scene_vram_limit_mib")) === 8192, 5000)))
            v.push(`the player's guard player.scene_vram_limit_mib is ${J(await playerGet("player.scene_vram_limit_mib"))}, want 8192 (the card's total)`);
          // live: 4096 typed is saved, reaches the player at once, and the line leaves
          const sOut = js(`return await ${VC_SAMPLE(900)}`);
          await sleep(60); await vcTyped(4096);
          const fout = await sOut;
          if (!(await waitFor(async () => (await field("sceneVramLimitMib")) === 4096, SAVE_MS))) v.push(`4096 typed saved as ${await field("sceneVramLimitMib")}`);
          if (!(await waitFor(async () => (await playerGet("player.scene_vram_limit_mib")) === 4096, 5000)))
            v.push(`4096 saved: the player's guard is ${J(await playerGet("player.scene_vram_limit_mib"))}, want 4096`);
          const b = await capRead();
          if (b?.value !== "4096" || b?.note != null) v.push(`4096 saved shows ${J(b)}, want 4096 and no line`);
          // a smaller card (stubbed: 2048) read after the tab shows: the line comes in over the settled page
          await stubTotal(2048, 1800);
          await sleep(mode === "on" ? 1300 : 600);
          const fin = await js(`return await ${VC_SAMPLE(1600)}`);
          const c = await capRead();
          if (c?.max !== "2048" || c?.value !== "2048" || !/2048/.test(c?.note ?? "") || !/4096/.test(c?.note ?? "")) v.push(`a stubbed card of 2048 MiB: ${J(c)}, want max 2048, 2048 shown, a line naming 2048 and the saved 4096`);
          if (mode === "on") {
            v.push(...MO.judge("the line out", fout.note, { leave: true, still: false, maxMs: 600 }));
            v.push(...MO.judge("the line in", fin.note, { appear: true, still: false, maxMs: 600 }));
            const rising = fin.note.filter((f, i, arr) => f[1] != null && f[1] > 0.05 && f[1] < 0.95 && Math.abs(f[3] - arr.at(-1)[3]) > 0.5).length;
            if (rising < 2) v.push(`motion on: the line didn't rise in (${rising} frames mid-rise)`);
          } else {
            v.push(...MO.judge(`motion ${mode}, the line out`, fout.note, { leave: true }));
            v.push(...MO.judge(`motion ${mode}, the line in`, fin.note, { appear: true }));
          }
          // unknown: 65536 and the line says so
          await setSettings({ SceneVramLimitMib: 100000 }); await load();
          await stubTotal(null);
          await waitFor(async () => (await capRead())?.note != null, 5000);
          const d = await capRead();
          if (d?.max !== "65536" || d?.value !== "65536" || !/isn.t known/.test(d?.note ?? "")) v.push(`an unknown card total: ${J(d)}, want max 65536, 65536 shown, a line saying it isn't known`);
          await stubTotal(undefined);
        } finally {
          await reducedMotion(false);
          await setSettings({ SettingsLevel: "standard", LimitVramPerScene: false, SceneVramLimitMib: 2048, Morphs: true });
        }
        return v;
      });
    }

    // fonts:gone — scene fonts come from fontconfig like any app's (docs/decisions.md § "Scene fonts come from fontconfig, not a
    // Windows install"): no Windows-fonts row at any level under liascape-player, and old keys a settings.json still carries
    // bring none back. Proves something only where "Play scenes" (the rows' old neighbour) shows.
    await cell("fonts:gone — no \"Use Windows fonts in scenes\" / \"Windows fonts folder\" row at any level", async () => {
      const v = [];
      const eng = (await http("GET", "/player-engine")).json;
      if (eng?.available !== true) return [`the stack's liascape-player isn't available (${J(eng?.reason)}) — proved nothing`];
      try {
        await setSettings({ UseWindowsFonts: true, WindowsFontsFolder: "/mnt/win/Windows/Fonts" });
        for (const lv of ["basic", "standard", "advanced", "expert"]) {
          await setSettings({ SettingsLevel: lv });
          await load();
          if (!(await has("Play scenes"))) { v.push(`${lv}: no "Play scenes" row — proved nothing`); continue; }
          for (const gone of ["Use Windows fonts in scenes", "Windows fonts folder"])
            if (await has(gone)) v.push(`${lv}: the "${gone}" row still shows`);
          const words = await js(`return [...document.querySelectorAll(".settings .srow")].map((r) => r.textContent).filter((t) => /windows fonts/i.test(t))`);
          if (words.length) v.push(`${lv}: a row still talks about Windows fonts: ${J(words)}`);
        }
      } finally {
        await setSettings({ SettingsLevel: "standard" });
      }
      return v;
    });

    // ---- Settings levels: the rows the re-tier moved, each shown from exactly its level; never a heading with no row under
    // it (app/ui/src/settingsLevel.ts, views/Settings.tsx Row / Section)
    const LEVELS = ["basic", "standard", "advanced", "expert"];
    // label → the level it shows from (liascape-player; normalization and the scene memory cap on)
    const MOVED = {
      "Loudness target": "advanced", "Fade out after (ms)": "advanced", "Come back after (ms)": "advanced",
      "Disable video cache": "expert",
      "Fit to screen": "basic", "Read-ahead buffer (MiB)": "expert", "Look-back buffer (MiB)": "expert",
      "Stopped scene shows": "expert", "Keep a scene renderer ready": "advanced",
      "Thumbnail shape": "basic", "Smooth window animations": "basic", "Text shadow": "advanced", "On hover": "advanced",
      "Not hovered": "advanced", "Wallpaper behind every tab": "standard",
      "Start with your desktop": "basic", "Show a tray icon": "basic", "Forget the whole library": "advanced",
      // neighbours that stay: their sections' other rows keep their own levels
      "Video frame rate cap": "standard", "Hardware decoding": "advanced", "toggle-mute": "standard", "Clear cached files": "basic",
    };
    // the dropped steamcmd mode's rows: none at any level, even with "steamcmd" stored (it reads as the default)
    const GONE = ["Download via steamcmd", "steamcmd path", "Steam username", "Sign in", "Open in the Steam app"];
    // every shown section (a heading on screen) holds a row or a button; the headings per level
    const sectionsAt = () => js(`return [...document.querySelectorAll(".settings .ssection")].filter((s) => getComputedStyle(s).display !== "none").map((s) => ({
      title: s.querySelector("h3")?.textContent.trim(), rows: [...s.querySelectorAll(".srow")].filter((r) => r.getClientRects().length).length,
      other: [...s.querySelectorAll(".btn")].filter((e) => e.getClientRects().length).length }))`);
    const emptyAt = (secs) => secs.filter((s) => !s.rows && !s.other).map((s) => s.title);

    await cell("levels:rows — every row the re-tier moved shows from exactly its level, its section's other rows keep theirs", async () => {
      const v = [];
      const eng = (await http("GET", "/player-engine")).json;
      if (eng?.available !== true) return [`the stack's liascape-player isn't available (${J(eng?.reason)}) — proved nothing`];
      try {
        for (const [k, lv] of LEVELS.entries()) {
          await setSettings({ NormalizeAudio: true, NoAudio: false, LimitVramPerScene: true, WorkshopDownloadMode: k % 2 ? "steampage" : "steamcmd" });
          await setSettings({ SettingsLevel: lv }); await load();
          const seen = await js(`return Object.fromEntries(${J([...Object.keys(MOVED), ...GONE])}.map((l) => [l, !!window.__x.row(l)]))`);
          for (const [label, from] of Object.entries(MOVED)) {
            const want = LEVELS.indexOf(lv) >= LEVELS.indexOf(from);
            if (seen[label] !== want) v.push(`${lv}: "${label}" ${seen[label] ? "shows" : "is missing"} (it's a ${from} row)`);
          }
          for (const label of GONE) if (seen[label]) v.push(`${lv}: a dropped download mode's "${label}" row shows`);
        }
      } finally {
        await setSettings({ SettingsLevel: "standard", NormalizeAudio: false, LimitVramPerScene: false, WorkshopDownloadMode: "steamapp" });
      }
      return v;
    });

    await cell("levels:volumeKey — Volume keys change offers a reset only when it was changed, and the reset saves auto", async () => {
      const v = [], R = J("Volume keys change");
      const reset = () => js(`const r = window.__x.row(${R}); return r ? !!r.querySelector(".s-reset") : null`);
      const saved = async () => { const s = (await http("GET", "/settings")).json; return s?.volumeKeyTarget; };
      try {
        await setSettings({ SettingsLevel: "advanced", VolumeKeyTarget: "auto" }); await load();
        const at = await reset();
        if (at === null) return ["no such row at Advanced: proved nothing"];
        if (at) v.push("at its default the row offers a reset, so it counts as a changed setting");
        await setSettings({ VolumeKeyTarget: "global" }); await load();
        if (!(await reset())) return [...v, "changed to global: no reset"];
        await js(`window.__x.row(${R}).querySelector(".s-reset").click(); return true`);
        if (!(await waitFor(async () => (await saved()) === "auto", 4000, 100))) v.push(`after the reset ${J(await saved())} is saved, not "auto"`);
      } finally { await setSettings({ SettingsLevel: "standard", VolumeKeyTarget: "auto" }); }
      return v;
    });

    await cell("levels:noEmptySection — at every level no section heading shows without a row under it", async () => {
      const v = [];
      try {
        for (const lv of LEVELS) {
          await setSettings({ SettingsLevel: lv }); await load();
          const secs = await sectionsAt();
          if (secs.length < 5) { v.push(`${lv}: only ${secs.length} sections shown — proved nothing`); continue; }
          for (const t of emptyAt(secs)) v.push(`${lv}: "${t}" shows its heading with nothing under it`);
          // the page top to bottom, one picture per screenful (settings-levels-<level>-<n>.png): a section that lost rows reflows
          const pages = await js(`const sc = document.querySelector(".scroll.settings"); return Math.min(10, Math.ceil(sc.scrollHeight / sc.clientHeight))`);
          for (let i = 0; i < pages; i++) {
            await js(`const sc = document.querySelector(".scroll.settings"); sc.scrollTop = ${i} * sc.clientHeight; return true`); await sleep(350);
            await shot(`levels-${lv}-${i}`);
          }
          await js(`document.querySelector(".scroll.settings").scrollTop = 0; return true`);
          // Basic: the Video, Startup and Playback sections open for their one Basic row each
          if (lv === "basic") {
            for (const [t, row] of [["Video", "Fit to screen"], ["Startup", "Start with your desktop|Show a tray icon"], ["Playback", "Pause behind windows"]]) {
              const s = secs.find((x) => x.title === t);
              if (!s) v.push(`basic: no "${t}" section (its "${row}" row is Basic)`);
              else if (s.rows !== row.split("|").length) v.push(`basic: "${t}" shows ${s.rows} rows, want just ${J(row.split("|"))}`);
            }
          }
        }
      } finally { await setSettings({ SettingsLevel: "standard" }); }
      return v;
    });

    await cell("cache:lines — one line per cache: its words, a themed tick, its folder's size; the thumbnails ticked", async () => {
      const v = [];
      writeFixtures();
      await setSettings({ SettingsLevel: "basic", Morphs: true }); await load();
      if (!(await js(`return !!document.querySelector("[data-cache-pick]")`))) return ["no cache picker ([data-cache-pick]) in Housekeeping"];
      await js(`await window.__x.show(document.querySelector("[data-cache-pick]")); return true`);
      await sleep(500);
      const lines = await js(`return [...document.querySelectorAll(".settings [data-cache-line]")].map((l) => { const c = l.querySelector("input[type=checkbox]"), cs = c && getComputedStyle(c);
        return { id: l.dataset.cacheLine, label: l.querySelector(".slabel-row")?.textContent.trim(), hint: l.querySelector(".shint")?.textContent ?? "", tag: l.tagName,
          box: !!c, themed: cs ? cs.appearance === "none" && cs.width === "18px" : false, checked: c?.checked }; })`);
      const ids = Object.keys(CACHE_DIRS);
      if (J(lines.map((l) => l.id)) !== J(ids)) v.push(`the lines are ${J(lines.map((l) => l.id))}, want ${J(ids)}`);
      for (const l of lines) {
        if (l.label !== CACHE_LABEL[l.id]) v.push(`${l.id}: labelled ${J(l.label)}, want ${J(CACHE_LABEL[l.id])}`);
        if (l.tag !== "LABEL") v.push(`${l.id}: the line isn't a <label> (a click on its words must tick it)`);
        if (!l.box || !l.themed) v.push(`${l.id}: no themed checkbox (${J(l)})`);
        if (l.checked !== ["thumbs", "we-thumbs"].includes(l.id)) v.push(`${l.id}: ${l.checked ? "ticked" : "unticked"} by default (only the thumbnails are)`);
        if (!l.hint) v.push(`${l.id}: no words on what clearing it costs`);
      }
      const sl = lines.find((l) => l.id === "scene-loudness");
      if (sl && !/measured again/.test(sl.hint)) v.push(`scene-loudness: its words don't say a clear means measuring again: ${J(sl.hint)}`);
      const api = (await http("GET", "/cache/size")).json;
      for (const id of ids) {
        const want = dirBytes(id), shown = await shownSize(id);
        // the stack's own logs grow while the cell runs: the logs line only has to read a size, and /cache/size list it
        if (id === "logs") { if (!/^(\d+(\.\d)? (KB|MB|GB)|Empty)$/.test(shown ?? "")) v.push(`logs: the size reads ${J(shown)}`); if (!api?.categories?.some((c) => c.id === "logs")) v.push("/cache/size has no logs"); continue; }
        if (shown !== sizeText(want)) v.push(`${id}: the size reads ${J(shown)}, want ${J(sizeText(want))} (${CACHE_DIRS[id]})`);
        const a = api?.categories?.find((c) => c.id === id);
        if (a?.bytes !== want) v.push(`/cache/size ${id}: ${J(a)}, want bytes ${want}`);
      }
      if (fs.existsSync(path.join(CACHE, "lwe-shaders"))) v.push("the stack made lwe-shaders — the \"Empty\" line proved nothing");
      const rect = await js(`const b = document.querySelector("[data-cache-pick]").getBoundingClientRect(); return { x: Math.round(b.x) - 10, y: Math.round(b.y) - 8, width: Math.round(b.width) + 20, height: Math.round(b.height) + 16 }`);
      await shot("cache-lines", rect);
      return v;
    });

    await cell("cache:disabled — \"Clear selected\" is off with nothing ticked or only empty caches ticked", async () => {
      const v = [];
      writeFixtures();
      await load();
      const dis = () => js(`return document.querySelector("[data-cache-clear]")?.disabled ?? null`);
      if (await dis() !== false) v.push(`the default ticks (non-empty thumbnails): disabled is ${await dis()}, want false`);
      await setTicks([]);
      if (await dis() !== true) v.push(`nothing ticked: disabled is ${await dis()}, want true`);
      await setTicks(["shaders"]);
      if (dirBytes("shaders") !== 0) v.push("the shader cache isn't empty — proved nothing");
      if (await dis() !== true) v.push(`only the empty shader cache ticked: disabled is ${await dis()}, want true`);
      await setTicks(["shaders", "media-art"]);
      if (await dis() !== false) v.push(`an empty and a full cache ticked: disabled is ${await dis()}, want false`);
      return v;
    });

    for (const mode of ["on", "off", "reduced"]) {
      await cell(`cache:clear:${mode} — only the ticked caches go; their sizes ease to "Empty"; the button turns off`, async () => {
        const v = [];
        await setSettings({ Morphs: mode !== "off" }); await reducedMotion(mode === "reduced");
        try {
          writeFixtures();
          await load();
          const noMotion = await js(`return document.documentElement.classList.contains("no-motion")`);
          if (noMotion !== (mode !== "on")) return [`:root.no-motion is ${noMotion} under motion ${mode} — proved nothing`];
          const pick = ["thumbs", "clips", "media-art"], keep = ["we-thumbs", "scene-loudness", "logs"];
          await setTicks(pick);
          const before = Object.fromEntries(Object.keys(CACHE_DIRS).map((id) => [id, dirBytes(id)]));
          for (const id of pick) if (!before[id]) return [`${id} holds nothing before the clear — proved nothing`];
          const p = await js(`return await window.__x.show(document.querySelector("[data-cache-clear]"))`);
          await sleep(300);
          const rect = await js(`const b = document.querySelector("[data-cache-pick]").getBoundingClientRect(); return { x: Math.round(b.x) - 10, y: Math.round(b.y) - 8, width: Math.round(b.width) + 20, height: Math.round(b.height) + 16 }`);
          const samp = js(`return await ${SIZE_SAMPLE(1700)}`);
          await sleep(60); await clickAt(p.x, p.y);
          await sleep(mode === "on" ? 300 : 90); await shot(`cache-mid-${mode}`, rect);
          const fr = await samp;
          // the files
          for (const [id, n] of FIX) {
            const f = path.join(CACHE, CACHE_DIRS[id], n), there = fs.existsSync(f) && (id !== "logs" || fs.statSync(f).size > 0); // a cleared current log stays, emptied
            if (pick.includes(id) && there) v.push(`${CACHE_DIRS[id]}/${n} survived the clear`);
            if (keep.includes(id) && !there) v.push(`${CACHE_DIRS[id]}/${n} was deleted though ${id} wasn't ticked`);
          }
          for (const f of BYSTANDERS) if (!fs.existsSync(path.join(CACHE, f))) v.push(`${f} (beside the caches) was deleted`);
          // the sizes, per frame
          for (const id of pick) {
            const seen = fr.map((f) => f.lines[id]).filter(Boolean);
            const shownTx = seen.map((faces) => faces.filter((x) => x.o > 0.05).map((x) => x.tx));
            const start = sizeText(before[id]), end = sizeText(dirBytes(id));
            const last = seen[seen.length - 1]?.find((x) => x.on);
            if (last?.tx !== end || !(last.o > 0.95)) v.push(`${id}: ends reading ${J(last)}, want ${J(end)} fully shown`);
            const between = [...new Set(shownTx.flat())].filter((t) => t !== start && t !== end);
            if (mode === "on") {
              if (between.length < 3) v.push(`${id}: motion on, the size didn't count down (in-between sizes ${J(between)})`);
              const inn = seen.filter((faces) => faces.some((x) => x.tx === end && x.o > 0.05 && x.o < 0.95 && Math.abs(x.ty) > 0.3)).length;
              if (end === "Empty" && inn < 2) v.push(`${id}: motion on, "Empty" didn't roll in (${inn} frames mid-roll)`);
            } else {
              if (between.length) v.push(`${id}: motion ${mode}, the size counted (${J(between.slice(0, 5))}) — want a cross-fade only`);
              const moved = seen.filter((faces) => faces.some((x) => Math.abs(x.ty) > 0.01 && x.o > 0.02));
              if (moved.length) v.push(`${id}: motion ${mode}, the words moved in ${moved.length} frames`);
              const mids = seen.filter((faces) => faces.some((x) => x.o > 0.05 && x.o < 0.95)).length;
              if (!mids) v.push(`${id}: motion ${mode}, the new size popped in — no in-between opacity frame`);
              const k0 = seen.findIndex((faces) => faces.some((x) => x.tx === end && x.o > 0.05)), k1 = seen.findIndex((faces) => faces.some((x) => x.tx === end && x.o >= 0.95));
              if (k0 >= 0 && k1 >= 0 && fr[k1].t - fr[k0].t > 300) v.push(`${id}: motion ${mode}, the fade took ${fr[k1].t - fr[k0].t} ms (want ≈ 120)`);
            }
            // a face keeps its words while it fades out: only the shown one may count
            for (const i of [0, 1]) {
              const fading = seen.filter((faces) => faces[i] && !faces[i].on && faces[i].o > 0.05).map((faces) => faces[i].tx);
              if (new Set(fading).size > 1) v.push(`${id}: a leaving face changed its words while it faded (${J([...new Set(fading)])})`);
            }
          }
          for (const id of keep) {
            const texts = new Set(fr.map((f) => f.lines[id]?.find((x) => x.on)?.tx));
            if (texts.size !== 1 || !texts.has(sizeText(before[id]))) v.push(`${id} (unticked): its size changed (${J([...texts])})`);
          }
          const after = await js(`return { dis: document.querySelector("[data-cache-clear]").disabled, freed: document.querySelector("[data-cache-freed]")?.textContent,
            fo: +getComputedStyle(document.querySelector("[data-cache-freed]")).opacity }`);
          const freed = pick.reduce((n, id) => n + before[id] - dirBytes(id), 0);
          if (after.dis !== true) v.push("\"Clear selected\" stays on with every ticked cache empty");
          if (after.freed !== `Freed ${fmtBytes(freed)}` || !(after.fo > 0.95)) v.push(`the note reads ${J(after.freed)} (opacity ${after.fo}), want ${J(`Freed ${fmtBytes(freed)}`)}`);
          const fo = fr.map((f) => f.freed).filter((o) => o != null);
          if (!fo.some((o) => o > 0.05 && o < 0.95)) v.push(`"Freed" popped in — no in-between opacity frame (${J([...new Set(fo)].slice(0, 8))})`);
          await shot(`cache-done-${mode}`, rect);
          return v;
        } finally { await reducedMotion(false); }
      });
    }
    await setSettings({ Morphs: true });

    await cell("cache:look — hover glow (none under no-glow), theme colours, bg-live adds no fill; pictures", async () => {
      const v = [];
      writeFixtures();
      await load();
      const C = (expr) => js(`const p = document.createElement("i"); p.style.color = ${J(expr)}; document.body.append(p); const c = getComputedStyle(p).color; p.remove(); return c`);
      const lit = (sh) => !!sh && sh !== "none" && sh.split(/,(?![^(]*\))/).some((part) => {
        const m = /rgba?\(([^)]*)\)/.exec(part); if (!m) return false; const c = m[1].split(",").map(Number); return c.length < 4 || c[3] > 0; });
      const id = "thumbs";
      const p = await js(`return await window.__x.show(document.querySelector(${J(LINE(id))} + " .slabel-row"))`);
      const rect = await js(`const b = document.querySelector("[data-cache-pick]").getBoundingClientRect(); return { x: Math.round(b.x) - 10, y: Math.round(b.y) - 8, width: Math.round(b.width) + 20, height: Math.round(b.height) + 16 }`);
      const read = () => js(`const l = document.querySelector(${J(LINE(id))}), b = getComputedStyle(l, "::before"), c = getComputedStyle(l.querySelector("input"));
        return { bar: b.boxShadow, barO: +b.opacity, box: c.boxShadow, bg: getComputedStyle(l).backgroundColor, size: getComputedStyle(document.querySelector('[data-cache-size="${id}"]')).color }`);
      await mv(5, 5, 300);
      await shot("cache-rest", rect);
      const rest = await read();
      if (rest.size !== await C("var(--subtext)")) v.push(`the size is ${rest.size}, want --subtext ${await C("var(--subtext)")}`);
      await mv(p.x, p.y, 400);
      const hov = await read();
      if (!(hov.barO > 0.9) || !lit(hov.bar)) v.push(`hovered, the line's accent bar doesn't glow (${J(hov)})`);
      if (!lit(hov.box)) v.push(`hovered, its ticked box doesn't glow (${hov.box})`);
      await shot("cache-hover", rect);
      await js(`document.documentElement.classList.add("no-glow"); return true`); await sleep(300);
      const ng = await read();
      if (lit(ng.bar) || lit(ng.box)) v.push(`no-glow: still glowing (${J(ng)})`);
      await shot("cache-hover-noglow", rect);
      await js(`document.documentElement.classList.remove("no-glow"); document.documentElement.classList.add("bg-live"); return true`); await mv(5, 5, 300);
      const bl = await read();
      // rgb() / rgba() / color(srgb … / a): the alpha, 1 when none is given
      const alpha = (c) => +(/\/\s*([0-9.]+)\s*\)$/.exec(c)?.[1] ?? /rgba\([^)]*,\s*([0-9.]+)\)/.exec(c)?.[1] ?? (/^(rgb|color)\(/.test(c) ? 1 : 0));
      if (alpha(bl.bg) > 0.01) v.push(`bg-live: the line has a fill of its own (${bl.bg}); the section card carries the darkness`);
      const card = await js(`return getComputedStyle(document.querySelector("[data-cache-pick]").closest(".ssection")).backgroundColor`);
      if (!(alpha(card) > 0 && alpha(card) < 1)) v.push(`bg-live: the section card isn't a see-through dark fill (${card})`);
      await shot("cache-bglive", rect);
      await js(`document.documentElement.classList.remove("bg-live"); return true`);
      // "Freed" in --success
      await setTicks(["media-art"]);
      const q = await js(`return await window.__x.show(document.querySelector("[data-cache-clear]"))`);
      await clickAt(q.x, q.y);
      await waitFor(() => js(`return +getComputedStyle(document.querySelector("[data-cache-freed]")).opacity > 0.95`), SAVE_MS);
      const fc = await js(`return getComputedStyle(document.querySelector("[data-cache-freed]")).color`);
      if (fc !== await C("var(--success)")) v.push(`"Freed" is ${fc}, want --success ${await C("var(--success)")}`);
      await mv(5, 5, 900);
      await shot("cache-freed", rect);
      return v;
    });

    // ---- Housekeeping: "Clear crash marks" (Settings.tsx CrashMarks; the backend's POST /library/clear-crash-all) ----
    const SC = JSON.parse(E.LIASCAPE_SCENES || "[]");
    const scIdx = SC.length ? path.join(path.dirname(SC[0]), "index.json") : null;
    const markCrashed = (keys) => {
      const j = JSON.parse(fs.readFileSync(scIdx, "utf8"));
      for (const sc of SC) { const k = path.basename(sc); if (j[k]) delete j[k].crashed; }
      for (const k of keys) j[k] = { ...(j[k] || {}), crashed: true };
      fs.writeFileSync(scIdx + ".ps", JSON.stringify(j)); fs.renameSync(scIdx + ".ps", scIdx);
    };
    const CRASH_BTN = ".settings [data-crash-clear-all]";
    const crashRead = () => js(`const b = document.querySelector(${J(CRASH_BTN)}); if (!b) return null;
      return { dis: b.disabled, n: b.dataset.crashN, shown: [...b.querySelectorAll(".xfade > *")].filter((x) => !x.hasAttribute("data-off")).map((x) => x.textContent),
        label: b.getAttribute("aria-label"), row: window.__x.row("Clear crash marks") === b.closest(".srow") }`);
    const crashRect = () => js(`const r = window.__x.row("Clear crash marks").getBoundingClientRect(); return { x: Math.round(r.x) - 8, y: Math.round(r.y) - 8, width: Math.round(r.width) + 16, height: Math.round(r.height) + 16 }`);
    const crashKeys = SC.slice(0, 2).map((x) => path.basename(x));

    await cell("crash:count — the row names how many are marked; with none it is off and says so", async () => {
      if (SC.length < 2) return ["the stack has fewer than two scenes — proved nothing"];
      const v = [];
      try {
        markCrashed(crashKeys); await load();
        const on = await crashRead();
        if (!on) return ['no "Clear crash marks" button in Housekeeping'];
        if (!on.row) v.push('the button isn\'t in a row labelled "Clear crash marks"');
        if (on.dis || J(on.shown) !== J(["Clear 2 marks"])) v.push(`s1 + s2 marked: ${J(on)} (want "Clear 2 marks", on)`);
        markCrashed([]); await load();
        const off = await crashRead();
        if (!off?.dis || J(off.shown) !== J(["No crash marks"])) v.push(`nothing marked: ${J(off)} (want "No crash marks", off)`);
      } finally { markCrashed([]); }
      return v;
    });

    for (const mode of ["on", "off", "reduced"]) {
      await cell(`crash:clear:${mode} — Clear lifts every mark; the words swap to "No crash marks" (roll on, cross-fade off)`, async () => {
        if (SC.length < 2) return ["the stack has fewer than two scenes — proved nothing"];
        const v = [];
        await setSettings({ Morphs: mode !== "off" }); await reducedMotion(mode === "reduced");
        try {
          markCrashed(crashKeys); await load();
          const noMotion = await js(`return document.documentElement.classList.contains("no-motion")`);
          if (noMotion !== (mode !== "on")) return [`:root.no-motion is ${noMotion} under motion ${mode} — proved nothing`];
          const pre = await crashRead();
          if (!pre || pre.dis) return [`s1 + s2 marked: no enabled Clear (${J(pre)}) — proved nothing`];
          const p = await js(`return await window.__x.show(document.querySelector(${J(CRASH_BTN)}))`);
          await sleep(300);
          const rect = await crashRect();
          // its layout box (the press squeezes it on `transform`, which the frames' rects include): the same before and after
          const box = () => js(`const b = document.querySelector(${J(CRASH_BTN)}); return [b.offsetWidth, b.offsetLeft, b.offsetTop]`);
          const box0 = await box();
          const samp = js(`return await ${SAMPLE(CRASH_BTN, null, 900, 900)}`);
          await sleep(60); await clickAt(p.x, p.y);
          await sleep(mode === "on" ? 150 : 60); await shot(`crash-mid-${mode}`, rect);
          const fr = await samp;
          v.push(...judgeSwap("the Clear button", fr, mode, { onIdx: 1, back: false, steady: false }));
          const box1 = await box();
          if (J(box0) !== J(box1)) v.push(`the button's layout box changed with its words (${J(box0)} → ${J(box1)}: width, left, top)`);
          const post = await crashRead();
          if (!post?.dis || J(post.shown) !== J(["No crash marks"])) v.push(`after Clear: ${J(post)} (want "No crash marks", off)`);
          const idx = JSON.parse(fs.readFileSync(scIdx, "utf8"));
          for (const k of crashKeys) if (idx[k]?.crashed) v.push(`after Clear: ${k}'s index entry still crashed`);
          const lib = (await http("GET", "/library")).json ?? [];
          if (lib.some((i) => i.hasCrashed)) v.push(`after Clear: /library still lists ${lib.filter((i) => i.hasCrashed).map((i) => i.title)} crashed`);
          await mv(5, 5, 300); await shot(`crash-done-${mode}`, rect);
        } finally { markCrashed([]); await reducedMotion(false); }
        return v;
      });
    }
    await setSettings({ Morphs: true });

    await cell("crash:look — hover glow (none under no-glow), off dims without a glow, bg-live see-through; pictures", async () => {
      if (SC.length < 2) return ["the stack has fewer than two scenes — proved nothing"];
      const v = [];
      const lit = (sh) => !!sh && sh !== "none" && sh.split(/,(?![^(]*\))/).some((part) => {
        const m = /rgba?\(([^)]*)\)/.exec(part); if (!m) return false; const c = m[1].split(",").map(Number); return c.length < 4 || c[3] > 0; });
      const alpha = (c) => +(/\/\s*([0-9.]+)\s*\)$/.exec(c)?.[1] ?? /rgba\([^)]*,\s*([0-9.]+)\)/.exec(c)?.[1] ?? (/^(rgb|color)\(/.test(c) ? 1 : 0));
      const C = (expr) => js(`const p = document.createElement("i"); p.style.color = ${J(expr)}; document.body.append(p); const c = getComputedStyle(p).color; p.remove(); return c`);
      const read = () => js(`const b = document.querySelector(${J(CRASH_BTN)}), cs = getComputedStyle(b); return { glow: cs.boxShadow, color: cs.color, bg: cs.backgroundColor, o: +cs.opacity }`);
      try {
        markCrashed(crashKeys); await load();
        const p = await js(`return await window.__x.show(document.querySelector(${J(CRASH_BTN)}))`);
        const rect = await crashRect();
        await mv(5, 5, 300); await shot("crash-rest", rect);
        const rest = await read();
        if (rest.color !== await C("var(--text)")) v.push(`its words are ${rest.color}, want --text`);
        await mv(p.x, p.y, 400);
        const hov = await read();
        if (!lit(hov.glow)) v.push(`hovered, it doesn't glow (${hov.glow})`);
        await shot("crash-hover", rect);
        await js(`document.documentElement.classList.add("no-glow"); return true`); await sleep(300);
        if (lit((await read()).glow)) v.push(`no-glow: hovered, it still glows (${(await read()).glow})`);
        await shot("crash-hover-noglow", rect);
        await js(`document.documentElement.classList.remove("no-glow"); document.documentElement.classList.add("bg-live"); return true`); await mv(5, 5, 300);
        const bl = await read();
        if (!(alpha(bl.bg) < 1)) v.push(`bg-live: its fill is opaque (${bl.bg})`);
        await shot("crash-bglive", rect);
        await js(`document.documentElement.classList.remove("bg-live"); return true`);
        markCrashed([]); await load();
        const q = await js(`return await window.__x.show(document.querySelector(${J(CRASH_BTN)}))`);
        await mv(q.x, q.y, 400);
        const off = await read();
        if (lit(off.glow)) v.push(`off and hovered, it glows (${off.glow})`);
        if (!(off.o < 0.8)) v.push(`off, it isn't dimmed (opacity ${off.o})`);
        await shot("crash-off-hover", await crashRect());
        await mv(5, 5, 100);
      } finally { markCrashed([]); }
      return v;
    });

    // ---- Sound: the mute button at the end of the Volume row (components/MuteButton.tsx, the sidebar's chip) ----
    // what the page shows of the Volume row and its mute button; `eff` = an element's opacity as seen (the product up the tree)
    const MUTE_READ = `const r = window.__x.row("Volume"), b = r?.querySelector("[data-wall-mute]"), s = r?.querySelector("input[type=range]"), n = window.__x.row("Audio normalization");
      const eff = (e) => { let o = 1; for (let x = e; x && x.nodeType === 1; x = x.parentElement) o *= +getComputedStyle(x).opacity; return +o.toFixed(3); };
      const bx = b?.getBoundingClientRect(), sx = s?.getBoundingClientRect(), rx = r?.getBoundingClientRect();
      return { row: !!r, btn: !!b, tag: b?.tagName, label: b?.getAttribute("aria-label"), pressed: b?.getAttribute("aria-pressed"), on: b?.classList.contains("side-mute") && b.classList.contains("on"),
        glyph: b?.querySelector("svg")?.getAttribute("class")?.match(/lucide-[a-z0-9-]+/g)?.pop(), hint: r?.querySelector(".shint")?.textContent,
        sliderDisabled: s?.disabled, sliderOp: s ? eff(s) : null, labelOp: r ? eff(r.querySelector(".slabel")) : null, btnOp: b ? eff(b) : null, rowOp: r ? eff(r) : null,
        normOp: n ? eff(n) : null, boxes: !!r?.querySelector("input[type=checkbox]"),
        geo: bx && { w: bx.width, h: bx.height, dx: +(bx.left - sx.right).toFixed(1), dy: +((bx.top + bx.height / 2) - (sx.top + sx.height / 2)).toFixed(1), dr: +(rx.right - 9 - bx.right).toFixed(1) } }`;
    const muteRead = () => js(MUTE_READ);
    // the Volume row and the one below it, for the pictures
    const muteRect = () => js(`const r = window.__x.row("Volume").getBoundingClientRect(), n = window.__x.row("Audio normalization").getBoundingClientRect();
      return { x: Math.round(r.x) - 8, y: Math.round(r.y) - 8, width: Math.round(r.width) + 16, height: Math.round(n.bottom - r.top) + 16 }`);
    const muteAt = () => js(`return await window.__x.show(window.__x.row("Volume")?.querySelector("[data-wall-mute]"))`);

    for (const level of ["basic", "expert"]) {
      await cell(`mute:row:${level} — Sound has no "Mute wallpapers" row; the Volume row ends in the shared mute chip, which saves noAudio and dims the slider`, async () => {
        const v = [];
        await setSettings({ SettingsLevel: level, NoAudio: false, Volume: 70, NormalizeAudio: true }); await load();
        if (await has("Mute wallpapers")) v.push('the row "Mute wallpapers" is still there (the checkbox)');
        let st = await muteRead();
        if (!st.row) return [...v, 'no "Volume" row'];
        if (!st.btn) return [...v, "the Volume row has no [data-wall-mute] button"];
        if (st.boxes) v.push("the Volume row still holds a checkbox");
        if (st.tag !== "BUTTON" || !st.on) v.push(`the control isn't the sidebar's chip (${J({ tag: st.tag, on: st.on })}): want button.side-mute.on while sound plays`);
        if (st.label !== "Mute wallpapers" || st.pressed !== "true") v.push(`sound on: aria-label ${J(st.label)} / aria-pressed ${J(st.pressed)}, want "Mute wallpapers" / "true"`);
        if (st.glyph !== "lucide-volume-2") v.push(`sound on: the glyph is ${st.glyph}, want lucide-volume-2`);
        if (st.hint !== "70%") v.push(`sound on: the Volume hint reads ${J(st.hint)}, want "70%"`);
        if (st.sliderDisabled || st.sliderOp < 0.99 || st.btnOp < 0.99) v.push(`sound on: slider disabled ${st.sliderDisabled}, slider ${st.sliderOp} / chip ${st.btnOp} opacity`);
        if (st.geo && (Math.abs(st.geo.w - 32) > 0.5 || Math.abs(st.geo.h - 32) > 0.5)) v.push(`the chip is ${st.geo.w}×${st.geo.h}, want 32×32 like the sidebar's`);
        if (st.geo && st.geo.dx < 4) v.push(`the chip isn't after the slider (its left is ${st.geo.dx}px from the slider's right)`);
        if (st.geo && Math.abs(st.geo.dy) > 1.5) v.push(`the chip is ${st.geo.dy}px off the slider's centre line`);
        if (st.geo && Math.abs(st.geo.dr) > 1.5) v.push(`the chip's right edge is ${st.geo.dr}px from the row's control edge`);
        const p = await muteAt();
        await shot(`mute-${level}-on`, await muteRect());
        await clickAt(p.x, p.y);
        if (!(await waitFor(async () => (await field("noAudio")) === true, SAVE_MS))) return [...v, `a click saved noAudio ${await field("noAudio")}, want true`];
        await waitFor(async () => (await muteRead()).label === "Unmute wallpapers", 3000); await sleep(450);
        st = await muteRead();
        if (st.label !== "Unmute wallpapers" || st.pressed !== "false" || st.on) v.push(`muted: aria-label ${J(st.label)} / pressed ${J(st.pressed)} / on ${st.on}, want "Unmute wallpapers" / "false" / off`);
        if (st.glyph !== "lucide-volume-x") v.push(`muted: the glyph is ${st.glyph}, want lucide-volume-x`);
        if (st.hint !== "muted") v.push(`muted: the Volume hint reads ${J(st.hint)}, want "muted"`);
        if (!st.sliderDisabled) v.push("muted: the slider is still enabled");
        if (!(st.sliderOp > 0.3 && st.sliderOp < 0.6) || !(st.labelOp > 0.3 && st.labelOp < 0.6)) v.push(`muted: slider ${st.sliderOp} / label ${st.labelOp} opacity, want ≈ .45 (dimmed)`);
        if (st.btnOp < 0.99 || st.rowOp < 0.99) v.push(`muted: the chip is dimmed with the row (chip ${st.btnOp}, row ${st.rowOp}) — it is the way back`);
        if (!(st.normOp > 0.3 && st.normOp < 0.6)) v.push(`muted: "Audio normalization" opacity ${st.normOp}, want ≈ .45 (dimmed as before)`);
        await shot(`mute-${level}-muted`, await muteRect());
        await clickAt(p.x, p.y);
        if (!(await waitFor(async () => (await field("noAudio")) === false, SAVE_MS))) return [...v, `a second click saved noAudio ${await field("noAudio")}, want false`];
        await waitFor(async () => (await muteRead()).label === "Mute wallpapers", 3000);
        st = await muteRead();
        if (st.sliderDisabled || !st.on) v.push(`unmuted again: slider disabled ${st.sliderDisabled}, chip on ${st.on}`);
        await mv(5, 5);
        await setSettings({ SettingsLevel: "standard", NormalizeAudio: false });
        return v;
      });
    }

    // the Volume row's reset puts the sound back as well as the level: shown while muted or off 100 %, one click → sound at
    // 100 %, and gone at 100 % with sound
    await cell("mute:reset — the Volume row's reset unmutes and puts the level back to 100 %; it shows only while either is off", async () => {
      const v = [];
      const resetBtn = () => js(`const b = window.__x.row("Volume")?.querySelector(".s-reset"); return b ? await window.__x.show(b) : null`);
      await setSettings({ SettingsLevel: "standard", NoAudio: false, Volume: 100 }); await load();
      if (await resetBtn()) v.push("sound on at 100 %: the Volume row shows a reset button (nothing is off)");
      await setSettings({ NoAudio: true, Volume: 70 }); await load();
      const p = await resetBtn();
      if (!p) return [...v, "muted at 70 %: the Volume row has no reset button"];
      await clickAt(p.x, p.y);
      if (!(await waitFor(async () => (await field("noAudio")) === false && (await field("volume")) === 100, SAVE_MS)))
        v.push(`after the reset: noAudio ${await field("noAudio")} / volume ${await field("volume")}, want false / 100`);
      if (!(await waitFor(async () => !(await resetBtn()), 3000))) v.push("after the reset the reset button still shows");
      await setSettings({ NoAudio: true, Volume: 100 }); await load();
      if (!(await resetBtn())) v.push("muted at 100 %: no reset button (muted is off the sound)");
      await mv(5, 5);
      await setSettings({ NoAudio: false, Volume: 100 });
      return v;
    });

    // the glyph pops once on the user's click (motion on: in-between sizes; off / prefers-reduced-motion: it just swaps) and
    // never on load; the slider's dimming eases in either way (a fade is allowed with motion off)
    for (const mode of ["on", "off", "reduced"]) {
      await cell(`mute:motion:${mode} — the new glyph pops on a click (motion on), only swaps with motion ${mode === "on" ? "off" : mode}; nothing pops on load`, async () => {
        await setSettings({ SettingsLevel: "standard", Morphs: mode !== "off", NoAudio: false, Volume: 70 }); await reducedMotion(mode === "reduced"); await load();
        try {
          const noMotion = await js(`return document.documentElement.classList.contains("no-motion")`);
          if (noMotion !== (mode !== "on")) return [`:root.no-motion is ${noMotion} under motion ${mode} — proved nothing`];
          const v = [];
          if (await js(`return !!window.__x.row("Volume")?.querySelector("[data-wall-mute] .ico-pop")`)) v.push("the glyph pops on load (.ico-pop before any click)");
          const p = await muteAt(); if (!p) return [...v, "no [data-wall-mute] button"];
          const samp = js(`return await (() => new Promise((res) => { const out = []; const t0 = performance.now();
            const f = () => { const t = Math.round(performance.now() - t0), b = window.__x.row("Volume")?.querySelector("[data-wall-mute]"), g = b?.querySelector(".side-mute-ico"), s = window.__x.row("Volume")?.querySelector("input[type=range]");
              out.push({ t, scale: g ? +new DOMMatrix(getComputedStyle(g).transform).a.toFixed(3) : null, anims: g ? g.getAnimations().map((a) => Object.keys(a.effect.getKeyframes()[0] ?? {}).filter((k) => !["offset", "easing", "composite", "computedOffset"].includes(k)).join("+")) : [],
                glyph: b?.querySelector("svg")?.getAttribute("class")?.match(/lucide-[a-z0-9-]+/g)?.pop(), slider: s ? +getComputedStyle(s).opacity : null });
              if (t < 1100) requestAnimationFrame(f); else res(out); }; requestAnimationFrame(f); }))()`);
          await sleep(80); await clickAt(p.x, p.y);
          if (mode === "on") { await sleep(40); await shot("mute-pop-mid", await muteRect()); }
          const fr = await samp;
          if (!(await waitFor(async () => (await field("noAudio")) === true, SAVE_MS))) return [...v, "the click saved nothing — proved nothing"];
          const k = fr.findIndex((f) => f.glyph === "lucide-volume-x");
          if (k < 0) return [...v, `the glyph never turned to volume-x in the frames (${J([...new Set(fr.map((f) => f.glyph))])}) — proved nothing`];
          const after = fr.slice(k), mids = after.filter((f) => f.scale != null && f.scale > 0.62 && f.scale < 0.98);
          if (mode === "on") {
            if (mids.length < 3) v.push(`motion on: the new glyph popped through only ${mids.length} in-between sizes (want ≥ 3: ${J(after.slice(0, 8).map((f) => f.scale))})`);
            const props = [...new Set(after.flatMap((f) => f.anims))].filter((x) => x && !/^(transform|scale|opacity)$/.test(x));
            if (props.length) v.push(`motion on: the pop animates ${J(props)}, want transform / opacity only`);
          } else {
            const moved = after.filter((f) => f.scale != null && Math.abs(f.scale - 1) > 0.01);
            if (moved.length) v.push(`motion ${mode}: the glyph changed size in ${moved.length} frames (${J(moved[0])}), want a plain swap`);
          }
          const dim = fr.filter((f) => f.slider != null).map((f) => f.slider);
          if (Math.min(...dim) > 0.5) v.push(`the slider never dimmed in the frames (min opacity ${Math.min(...dim)})`);
          await shot(`mute-motion-${mode}`, await muteRect());
          return v;
        } finally { await reducedMotion(false); await mv(5, 5); await setSettings({ NoAudio: false, Morphs: true }); }
      });
    }

    // SwapText on the Volume row's hint ("70%" ↔ "muted"): a change of what the line says swaps (motion on: the old words leave
    // upwards, the new rise in, the box morphs its width; off / reduced: a cross-fade, nothing moves); the same kind of line
    // (the level the slider's hand or a key sets) changes in place at once
    for (const mode of ["on", "off", "reduced"]) {
      await cell(`text:swap:${mode} — the Volume hint swaps "70%" and "muted" in place (motion ${mode}); a level change alone is instant`, async () => {
        await setSettings({ SettingsLevel: "standard", Morphs: mode !== "off", NoAudio: false, Volume: 70 }); await reducedMotion(mode === "reduced"); await load();
        try {
          const HINT = ".settings .srow:has([data-wall-mute]) .shint"; // the hint, whatever it is drawn with
          if ((await js(`return document.documentElement.classList.contains("no-motion")`)) !== (mode !== "on")) return [`:root.no-motion doesn't follow motion ${mode} — proved nothing`];
          const v = [], motion = mode === "on";
          const hint = () => js(`return document.querySelector(${J(HINT)})?.textContent ?? null`);
          const seen = (fr) => fr.map((f) => f[1]).filter((x, i, a) => x != null && x !== a[i - 1]).join(" > ");
          const p = await muteAt(); if (!p) return ["no [data-wall-mute] button"];
          if ((await hint()) !== "70%") return [`the Volume hint reads ${J(await hint())}, want "70%" — proved nothing`];
          // the page's layouts WHILE the swap's morph runs (CDP Performance LayoutCount over a 150 ms window starting 330 ms after the
          // click: the click's own restyling, the row dimming, is over by then; the morph runs to ~500 ms), less the same window idle,
          // counted while the page only waits for frames (a pass that reads geometry per frame would force the layouts it counts).
          // Everything the swap animates is transform / scale / opacity: none a frame (an animated width costs one a frame)
          const d = win.webContents.debugger; await d.sendCommand("Performance.enable");
          const layouts = async () => (await d.sendCommand("Performance.getMetrics")).metrics.find((m) => m.name === "LayoutCount").value;
          const WAIT = `return await new Promise((res) => { const t0 = performance.now(); const f = () => performance.now() - t0 < 1100 ? requestAnimationFrame(f) : res(1); requestAnimationFrame(f); })`;
          const l0 = await layouts(); await sleep(150); const idle = (await layouts()) - l0;
          const wait = js(WAIT); await clickAt(p.x, p.y); await sleep(330);
          const l1 = await layouts(); await sleep(150); const cost = (await layouts()) - l1 - idle; await wait;
          console.log(`        layouts while the swap morphs (150 ms window): ${cost + idle} (idle ${idle})`);
          if (cost > 1) v.push(`${mode}: ${cost} layouts while the swap morphs (150 ms), want at most 1: not one a frame`);
          if (!(await waitFor(async () => (await hint()) === "muted", 2000))) return [...v, "the click never muted — proved nothing"];
          await clickAt(p.x, p.y); await waitFor(async () => (await hint()) === "70%", 2000); await sleep(800);
          const swap = async (shotAs) => {
            const fr = js(`return await ${MO.SWAP_SAMPLE(HINT, 1100)}`);
            await sleep(200); await clickAt(p.x, p.y);
            if (shotAs) { await sleep(110); await shot(shotAs, await muteRect()); }
            return fr;
          };
          const to = await swap(motion ? "text-swap-mid" : null);
          v.push(...MO.judgeSwap(`${mode}: 70% → muted`, to, "70%", "muted", { motion }));
          console.log(`        to muted: ${seen(to)}; new line opacity ${MO.brief(to.map((f) => [f[0], f[2]]))}; edge ${J([...new Set(to.map((f) => f[8]))].slice(0, 8))}`);
          if (await js(`return document.querySelector(${J(HINT)})?.querySelector(".swaptxt")?.dataset.prev ?? null`) !== null) v.push("the leaving line is still there after the swap");
          const back = await swap();
          v.push(...MO.judgeSwap(`${mode}: muted → 70%`, back, "muted", "70%", { motion }));
          // the level alone: no ghost, no animation, the number follows at once
          await sleep(500);
          const lvl = js(`return await ${MO.SWAP_SAMPLE(HINT, 500)}`);
          await sleep(150);
          await js(`const r = window.__x.row("Volume").querySelector("input[type=range]"); Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value").set.call(r, "40");
            r.dispatchEvent(new Event("input", { bubbles: true })); return true`); // the slider's own change, as a hand makes it
          const fr = await lvl;
          if (!fr.some((f) => f[1] === "40%")) v.push(`the level never reached the hint (${seen(fr)}) — proved nothing`);
          const ghost = fr.filter((f) => f[1] != null && (f[4] !== "none" || f[2] < 0.99 || f[3] !== 0));
          if (ghost.length) v.push(`a level change alone animated in ${ghost.length} frames (${J(ghost[0])}), want it at once`);
          return v;
        } finally { await reducedMotion(false); await mv(5, 5); await setSettings({ NoAudio: false, Volume: 100, Morphs: true }); }
      });
    }

    // SwapText block on the Transition style hint: a pick in its Select swaps the paragraph in place
    await cell("text:wrapHint — the Transition style hint swaps its wrapped paragraph in place (motion on, then off)", async () => {
      const v = [], STYLE = { reveal: "Reveal: the old one", frozen: "Frozen: both hold still" };
      let texts = null;
      const hint = () => js(`return document.querySelector("[data-probe-hint]")?.textContent ?? null`);
      try {
        for (const motion of [true, false]) {
          const m = motion ? "on" : "off";
          await setSettings({ SettingsLevel: "expert", Morphs: motion, TransitionMethod: "reveal" }); await load();
          if ((await js(`return document.documentElement.classList.contains("no-motion")`)) === motion) return [`:root.no-motion doesn't follow motion ${m} — proved nothing`];
          const tagged = await js(`const h = window.__x.row("Transition style")?.querySelector(".shint"); if (!h) return false; h.setAttribute("data-probe-hint", ""); h.scrollIntoView({ block: "center" }); return true`);
          if (!tagged) return [...v, "no Transition style row with a hint — proved nothing"];
          await sleep(500);
          const a = await hint();
          if (!(a ?? "").includes(STYLE.reveal)) return [...v, `the hint reads ${J(a)}, want the Reveal one — proved nothing`];
          const h0 = await js(`return document.querySelector("[data-probe-hint]").getBoundingClientRect().height`);
          // the pick as a hand makes it: the row's Select opened, its Frozen option clicked
          await js(`window.__x.row("Transition style").querySelector(".sel").click(); return true`); await sleep(400);
          const fr = js(`return await ${MO.SWAP_SAMPLE("[data-probe-hint]", 1100)}`);
          await sleep(200);
          if (!(await js(`const o = [...document.querySelectorAll(".sel-pop .sel-opt")].find((b) => b.textContent.trim() === "Frozen"); o?.click(); return !!o`))) return [...v, `motion ${m}: no Frozen option in the Select — proved nothing`];
          if (motion) { await sleep(160); await shot("text-wraphint-mid", await js(`const r = document.querySelector("[data-probe-hint]").closest(".srow").getBoundingClientRect(); return { x: r.x, y: r.y - 10, width: r.width, height: r.height + 20 }`)); }
          const f = await fr, b = await hint();
          if (!(b ?? "").includes(STYLE.frozen)) { v.push(`motion ${m}: the hint never followed the pick (${J(b)}) — proved nothing`); continue; }
          v.push(...MO.judgeSwap(`motion ${m}: reveal → frozen`, f, a, b, { motion, morph: false }));
          const h1 = await js(`return document.querySelector("[data-probe-hint]").getBoundingClientRect().height`);
          console.log(`        ${m}: ${f.map((x) => x[1] === a ? "a" : x[1] === b ? "b" : "?").filter((x, i, l) => x !== l[i - 1]).join(" > ")}; new line opacity ${MO.brief(f.map((x) => [x[0], x[2]]))}; hint height ${h0} → ${h1}`);
          texts = [a, b];
        }
        if (!texts) return v;
        // a window where the two wordings take different numbers of lines (each laid out in the room the row leaves its hint)
        const lines = () => js(`const row = window.__x.row("Transition style"), h = row.querySelector(".shint"), cs = getComputedStyle(row);
          const w = row.clientWidth - parseFloat(cs.paddingLeft) - parseFloat(cs.paddingRight) - parseFloat(cs.columnGap) - row.querySelector(".sctl").getBoundingClientRect().width;
          return ${J(texts)}.map((t) => { const d = document.createElement("div"); d.style.cssText = "position:absolute;visibility:hidden;width:" + w + "px"; d.textContent = t; h.append(d);
            const r = Math.round(d.getBoundingClientRect().height / parseFloat(getComputedStyle(d).fontSize)); d.remove(); return r; })`);
        for (const motion of [true, false]) {
          const m = `narrow, motion ${motion ? "on" : "off"}`;
          await setSettings({ Morphs: motion, TransitionMethod: "reveal" }); await load();
          let at = null, n = null;
          for (let w = 1200; w >= 480 && !at; w -= 16) { win.setSize(w, 900); await sleep(120); n = await lines(); if (n[0] !== n[1]) at = w; } // the wordings are a word or two apart in length
          await sleep(300); if (at) n = await lines();
          if (!at || n[0] === n[1]) { v.push(`${m}: no window width wraps the two wordings differently (${J(n)}) — proved nothing`); continue; }
          await js(`window.__x.row("Transition style").scrollIntoView({ block: "center" }); return true`); await sleep(500);
          for (const pick of ["Frozen", "Full-live"]) {
            await js(`window.__x.row("Transition style").querySelector(".sel").click(); return true`); await sleep(400);
            const fr = js(`return await new Promise((res) => { const out = [], t0 = performance.now(), row = window.__x.row("Transition style"), next = window.__x.row("Volume keys change");
              const seen = (e) => { const r = e.getBoundingClientRect(); return r.height > 0 && r.top >= 0 && r.bottom <= innerHeight && e.checkVisibility({ opacityProperty: true, visibilityProperty: true }); };
              const f = () => { const t = performance.now() - t0;
                out.push({ t: Math.round(t), text: row.querySelector(".shint").textContent, next: +next.getBoundingClientRect().top.toFixed(1), sel: +row.querySelector(".sel").getBoundingClientRect().top.toFixed(1), seen: seen(row) && seen(next) });
                if (t < 1000) requestAnimationFrame(f); else res(out); }; requestAnimationFrame(f); })`);
            await sleep(200);
            if (!(await js(`const o = [...document.querySelectorAll(".sel-pop .sel-opt")].find((b) => b.textContent.trim() === ${J(pick)}); o?.click(); return !!o`))) return [...v, `${m}: no ${pick} option in the Select — proved nothing`];
            if (motion && pick === "Frozen") { await sleep(110); await shot("text-wraphint-narrow", await js(`const r = window.__x.row("Transition style").getBoundingClientRect(); return { x: Math.round(r.x), y: Math.round(r.y) - 10, width: Math.round(r.width), height: Math.round(r.height) + 80 }`)); }
            const f = await fr, ys = (k) => [...new Set(f.map((x) => x[k]))];
            console.log(`        ${m}, ${at} px (${n.join(" / ")} em tall): → ${pick}: the next row at ${J(ys("next").slice(0, 6))}, the Select at ${J(ys("sel").slice(0, 6))}`);
            if (!f.every((x) => x.seen)) v.push(`${m}: the row or the one under it is off screen — proved nothing`);
            if (!f.at(-1).text.includes(`${pick}: both`) || f[0].text === f.at(-1).text) v.push(`${m}: the hint never followed the pick (${J(f.at(-1).text)}) — proved nothing`);
            for (const [k, what] of [["next", "the row under the hint"], ["sel", "the Select"]])
              if (Math.max(...ys(k)) - Math.min(...ys(k)) > 0.6) v.push(`${m}: → ${pick} moved ${what} (${J(ys(k).slice(0, 6))})`);
          }
        }
        return v;
      } finally { win.setSize(1400, 900); await reducedMotion(false); await setSettings({ TransitionMethod: "reveal", Morphs: true, SettingsLevel: "standard" }); }
    });

    await cell("mute:look — theme colours, hover glow (none under no-glow), bg-live; pictures", async () => {
      const v = [];
      await setSettings({ SettingsLevel: "standard", Morphs: true, Glows: true, NoAudio: false, Volume: 70 }); await load();
      const C = (expr) => js(`const p = document.createElement("i"); p.style.color = ${J(expr)}; document.body.append(p); const c = getComputedStyle(p).color; p.remove(); return c`);
      const lit = (sh) => !!sh && sh !== "none" && sh.split(/,(?![^(]*\))/).some((part) => {
        const m = /rgba?\(([^)]*)\)/.exec(part); if (!m) return false; const c = m[1].split(",").map(Number); return c.length < 4 || c[3] > 0; });
      const read = () => js(`const b = window.__x.row("Volume")?.querySelector("[data-wall-mute]"), cs = getComputedStyle(b); return { shadow: cs.boxShadow, bg: cs.backgroundColor, color: cs.color, border: cs.borderTopColor }`);
      const p = await muteAt(); if (!p) return ["no [data-wall-mute] button"];
      const rect = await muteRect();
      await mv(5, 5, 300);
      const on = await read();
      if (on.bg !== await C("var(--accent)") || on.color !== await C("var(--accent-fg)")) v.push(`sound on: ${J(on)} want the accent fill (${await C("var(--accent)")}) and --accent-fg text`);
      if (lit(on.shadow)) v.push(`at rest it glows (${on.shadow})`);
      await shot("mute-look-rest", rect);
      await mv(p.x, p.y, 400);
      if (!lit((await read()).shadow)) v.push(`hovered, no glow (${(await read()).shadow})`);
      await shot("mute-look-hover", rect);
      await js(`document.documentElement.classList.add("no-glow"); return true`); await sleep(300);
      if (lit((await read()).shadow)) v.push(`no-glow: still glowing (${(await read()).shadow})`);
      await shot("mute-look-noglow", rect);
      await js(`document.documentElement.classList.remove("no-glow"); document.documentElement.classList.add("bg-live"); return true`); await sleep(300);
      await shot("mute-look-bglive-on", rect);
      await js(`document.documentElement.classList.remove("bg-live"); return true`);
      await clickAt(p.x, p.y);
      if (!(await waitFor(async () => (await field("noAudio")) === true && (await muteRead()).label === "Unmute wallpapers", SAVE_MS))) return [...v, "a click never muted — proved nothing"];
      await mv(5, 5, 400);
      const off = await read();
      if (off.color !== await C("var(--text)")) v.push(`muted: the glyph is ${off.color}, want --text ${await C("var(--text)")}`);
      const a = /\/\s*([0-9.]+)\s*\)$/.exec(off.bg)?.[1] ?? /rgba\([^)]*,\s*([0-9.]+)\)/.exec(off.bg)?.[1] ?? 1;
      if (!(+a < 1)) v.push(`muted: the chip's fill ${off.bg} is opaque (want the sidebar chip's see-through material)`);
      await shot("mute-look-muted", rect);
      await js(`document.documentElement.classList.add("bg-live"); return true`); await sleep(300);
      await shot("mute-look-bglive-muted", rect);
      await js(`document.documentElement.classList.remove("bg-live"); return true`);
      await mv(5, 5);
      await setSettings({ NoAudio: false });
      return v;
    });

    // Watched folders' rows are framer layout nodes only while the section is on screen (views/Settings.tsx), which
    // remounts them when that changes: a control holding the keyboard focus must keep it. Tab from the control just above
    // the off-screen section lands on the first row's "Copy files" box and scrolls it into view; it keeps the focus (and the
    // ring), Space ticks it; scrolled out of view while focused, it still has the focus.
    await cell("watched:focus — Tab into the off-screen Watched folders keeps the focus on its control; Space ticks it; scrolled away it keeps it", async () => {
      const v = [];
      const dir = path.join(E.HOME, "watch-focus"); fs.mkdirSync(dir, { recursive: true });
      const copyOf = async () => ((await field("watchedFolders")) ?? []).find((w) => w.path === dir)?.copy;
      try {
        await setSettings({ SettingsLevel: "standard", Morphs: true });
        if ((await http("POST", "/library/watched", { path: dir, copy: false })).status !== 200) return ["couldn't add a watched folder — proved nothing"];
        await load();
        const SEC = `document.querySelector("[data-watched-add]")?.closest(".ssection")`;
        const IN_VIEW = `(() => { const s = ${SEC}, sc = document.querySelector(".scroll.settings"); if (!s || !sc) return null;
          const b = s.getBoundingClientRect(), c = sc.getBoundingClientRect(); return b.bottom > c.top && b.top < c.bottom; })()`;
        // the focus on the control right before the section in tab order, without scrolling to it
        const pre = await js(`if (!document.querySelector('[data-watched="${dir}"] [data-watched-copy]')) return { row: false };
          const sc = document.querySelector(".scroll.settings"); sc.scrollTop = 0; await window.__x.sleep(600);
          const all = [...sc.querySelectorAll("a[href], button, input, select, textarea, [tabindex]")]
            .filter((e) => !e.disabled && e.tabIndex >= 0 && e.getClientRects().length && !e.closest("[inert]"));
          const k = all.findIndex((e) => ${SEC}.contains(e)); if (k < 1) return { row: true, k };
          all[k - 1].focus({ preventScroll: true }); await window.__x.sleep(300);
          return { row: true, k, inView: ${IN_VIEW}, first: all[k].matches("[data-watched-copy]"), at: document.activeElement === all[k - 1] }`);
        if (!pre.row) return ["the watched folder's row isn't on Settings — proved nothing"];
        if (!pre.first) return [`the section's first tab stop isn't the row's "Copy files" box (${J(pre)}) — proved nothing`];
        if (pre.inView !== false || !pre.at) return [`the section wasn't off screen with the focus just above it (${J(pre)}) — proved nothing`];
        send({ type: "keyDown", keyCode: "Tab" }); send({ type: "keyUp", keyCode: "Tab" });
        await sleep(900);
        const FOCUS = `(() => { const a = document.activeElement; return { copy: !!a?.matches?.("[data-watched-copy]") && a.closest("[data-watched]")?.dataset.watched === ${J(dir)},
          tag: a?.tagName ?? null, ring: document.documentElement.classList.contains("kbd-nav") && !!a?.matches?.(":focus-visible"),
          inView: ${IN_VIEW} }; })()`;
        const a = await js(`return ${FOCUS}`);
        console.log(`        after Tab: ${J(a)}`);
        if (!a.inView) return [...v, `Tab didn't bring the section into view (${J(a)}) — proved nothing`];
        if (!a.copy) v.push(`after Tab the focus is on ${a.tag}, not the row's "Copy files" box: it was dropped when the section came into view`);
        else if (!a.ring) v.push("after Tab the focused box shows no focus ring (:root.kbd-nav + :focus-visible)");
        send({ type: "keyDown", keyCode: "Space" }); send({ type: "char", keyCode: " " }); send({ type: "keyUp", keyCode: "Space" });
        if (!(await waitFor(async () => (await copyOf()) === true, SAVE_MS))) v.push(`Space on the focused control didn't tick "Copy files" (copy ${await copyOf()})`);
        // scrolled out of view (a wheel would do the same) while it holds the focus
        await js(`document.activeElement.__kept = 1; document.querySelector(".scroll.settings").scrollTop = 0; return true`); await sleep(900);
        const b = await js(`return { ...${FOCUS}, same: document.activeElement?.__kept === 1 }`);
        console.log(`        scrolled away: ${J(b)}`);
        if (b.inView !== false) v.push(`scrolling to the top left the section in view (${J(b)}) — the scroll-away case proved nothing`);
        else if (!b.copy || !b.same) v.push(`scrolled out of view, the focus left the "Copy files" box (now ${b.tag}${b.copy ? ", a new element" : ""})`);
        return v;
      } finally {
        await js(`document.activeElement?.blur?.(); return true`).catch(() => {});
        await http("POST", "/library/watched", { path: dir, remove: true });
      }
    });

    // the live background behind Settings (components/WallpaperBg.tsx) after its video goes away. These run last: they
    // play, trash and import items, and the library is put back as it was (Undo) when they end.
    const BG = `const v = document.querySelector("video.settings-bg"); if (!v) return null;
      let p = null; try { p = new URL(v.getAttribute("src") || "", location.href).searchParams.get("path"); } catch { /* no src */ }
      const r = v.getBoundingClientRect(), cs = getComputedStyle(v);
      return { path: p, ready: v.readyState, err: v.error?.code ?? null,
        vis: r.width > 0 && r.height > 0 && cs.display !== "none" && cs.visibility === "visible" && +cs.opacity > 0 }`;
    const bgNow = () => js(BG);
    const libVids = async () => ((await http("GET", "/library")).json ?? []).filter((i) => !i.isScene && /\.(mp4|webm|mov|mkv|avi)$/i.test(i.videoPath));
    const showing = (b, p) => !!b && b.path === p && b.vis && b.ready >= 2 && b.err == null; // on screen, a frame decoded, no error
    // a copy of a library video imported under its own name, played, and the background on it after a fresh load; the
    // import lands in `box.mine` at once, so the caller's cleanup finds it whatever throws after
    async function playCopy(name, box) {
      const vids = await libVids();
      if (!vids.length) return { why: "no library video to copy — proved nothing" };
      const src = path.join(OUT, `${name}.mp4`); fs.copyFileSync(vids[0].videoPath, src);
      const mine = (await http("POST", "/library/import", { path: src, title: name })).json;
      if (!mine?.videoPath) return { why: `couldn't import ${name} — proved nothing` };
      box.mine = mine;
      await http("POST", "/apply", { path: mine.videoPath });
      if (!(await waitFor(async () => (await http("GET", "/current")).json?.path === mine.videoPath, SAVE_MS))) return { mine, why: `${name} never played — proved nothing` };
      await load();
      if (!(await waitFor(async () => showing(await bgNow(), mine.videoPath), 10000))) return { mine, why: `the background never showed the playing ${name} (${J(await bgNow())}) — proved nothing` };
      return { mine };
    }
    async function dropCopy(mine) {
      await http("POST", "/stop");
      if (!mine) return;
      const it = (await libVids()).find((i) => i.videoPath === mine.videoPath);
      if (it) await http("POST", "/library/delete", it);
    }

    // the Library's Delete, as the user does it: Ctrl-click each card (select), then the Delete key — one trash batch
    async function deleteInLibrary(titles) {
      await js(`await window.__x.tab("Library"); return true`);
      for (const t of titles) {
        const at = await js(`const c = [...document.querySelectorAll(".lib-title")].find((x) => x.dataset.title === ${J(t)})?.closest(".card"); if (!c) return null;
          c.scrollIntoView({ block: "center" }); await window.__x.sleep(400); const r = c.getBoundingClientRect();
          return { x: Math.round(r.x + r.width / 2), y: Math.round(r.y + r.height / 3) }`);
        if (!at) return `no Library card "${t}"`;
        send({ type: "mouseMove", ...at, modifiers: ["control"] }); await sleep(40);
        send({ type: "mouseDown", ...at, button: "left", clickCount: 1, modifiers: ["control"] }); await sleep(60);
        send({ type: "mouseUp", ...at, button: "left", clickCount: 1, modifiers: ["control"] }); await sleep(300);
      }
      send({ type: "keyDown", keyCode: "Delete" }); send({ type: "keyUp", keyCode: "Delete" });
      return null;
    }

    await cell("bg:removed — the played video trashed, the background moves to another library video; with no video left it goes dark", async () => {
      const v = [];
      // behind every tab, the way it was seen: the background stays mounted while the Library deletes
      const box = {};
      let undo = null; // the videos the empty case deleted, which its Undo must bring back
      try {
        await setSettings({ LiveWallpaperBehindAllTabs: true });
        const { mine, why } = await playCopy("bg-removed", box);
        if (why) return [why];
        const miss = await deleteInLibrary(["bg-removed"]);
        if (miss) return [`${miss} — proved nothing`];
        const left = await waitFor(async () => !(await libVids()).some((i) => i.videoPath === mine.videoPath), SAVE_MS);
        const others = (await libVids()).map((i) => i.videoPath);
        if (!left || !others.length) return [`the Library's Delete left ${J(others)} — proved nothing`];
        const moved = await waitFor(async () => { const b = await bgNow(); return others.includes(b?.path) && showing(b, b.path); }, 10000);
        const b = await bgNow();
        if (!moved) v.push(b?.path === mine.videoPath ? `the background still shows the trashed video (${J(b)})` : `the background isn't on another library video (${J(b)}, library ${J(others)})`);
        // no video left in the library (its scenes stay): nothing to show, dark
        await http("POST", "/stop");
        const rest = await libVids();
        undo = rest.map((i) => i.videoPath);
        const miss2 = await deleteInLibrary(rest.map((i) => i.title));
        if (miss2 || !(await waitFor(async () => !(await libVids()).length, SAVE_MS))) return [...v, `the library still lists videos after deleting them all (${miss2 ?? J((await libVids()).map((i) => i.title))}) — the empty case proved nothing`];
        if (!(await waitFor(async () => (await bgNow()) == null, 10000))) v.push(`with no library video the background still shows ${J(await bgNow())}, want dark (no video)`);
        return v;
      } finally {
        await setSettings({ LiveWallpaperBehindAllTabs: false });
        await dropCopy(box.mine);
        if (undo) {
          const r = await http("POST", "/library/undo");
          const back = await waitFor(async () => { const now = (await libVids()).map((i) => i.videoPath); return undo.every((p) => now.includes(p)); }, SAVE_MS);
          // a library left without its videos breaks whatever runs after: an error, never a quiet PASS
          if (r.status !== 200 || !back) throw new Error(`cleanup: Undo (${r.status}) didn't bring back every deleted video (${J(undo)})`);
        }
      }
    });

    await cell("bg:removedOutside — a trash posted outside the page reaches the open Library and the background; its undo brings the card back", async () => {
      const v = [];
      const box = {};
      let undo = false;
      const card = (t) => js(`return !![...document.querySelectorAll(".lib-title")].find((x) => x.dataset.title === ${J(t)})`);
      try {
        await setSettings({ LiveWallpaperBehindAllTabs: true });
        const { mine, why } = await playCopy("bg-removed-outside", box);
        if (why) return [why];
        await js(`await window.__x.tab("Library"); return true`);
        if (!(await waitFor(() => card("bg-removed-outside"), 10000))) return ["the copy has no Library card before the trash — proved nothing"];
        const it = (await libVids()).find((i) => i.videoPath === mine.videoPath);
        const others = (await libVids()).map((i) => i.videoPath).filter((p) => p !== mine.videoPath);
        if (!it || !others.length) return ["no other library video to move the background to — proved nothing"];
        // the page is not told by its own request: the probe posts it, as another window would
        const r = await http("POST", "/library/trash", { items: [it] });
        if (r.status !== 200) return [`POST /library/trash answered ${r.status} — proved nothing`];
        undo = true;
        if (!(await waitFor(async () => !(await card("bg-removed-outside")), 10000))) v.push("the open Library still shows the trashed card");
        if (!(await waitFor(async () => { const b = await bgNow(); return others.includes(b?.path) && showing(b, b.path); }, 10000))) {
          const b = await bgNow();
          v.push(b?.path === mine.videoPath ? `the background still shows the trashed video (${J(b)})` : `the background isn't on another library video (${J(b)})`);
        }
        const u = await http("POST", "/library/undo");
        undo = false;
        if (u.status !== 200 || !u.json?.ok) return [...v, `POST /library/undo answered ${u.status} ${J(u.json)} — proved nothing`];
        if (!(await waitFor(() => card("bg-removed-outside"), 10000))) v.push("after the undo the open Library doesn't show the card again");
        return v;
      } finally {
        await setSettings({ LiveWallpaperBehindAllTabs: false });
        if (undo) await http("POST", "/library/undo");
        await dropCopy(box.mine);
      }
    });

    await cell("bg:fileGone — the playing video's file vanished: the background shows another library video at once, never a blank error", async () => {
      const box = {};
      try {
        const { mine, why } = await playCopy("bg-file-gone", box);
        if (why) return [why];
        fs.rmSync(mine.videoPath);
        await load();
        const others = (await libVids()).map((i) => i.videoPath).filter((p) => p !== mine.videoPath);
        if (!others.length) return ["no other library video — proved nothing"];
        if (!(await waitFor(async () => { const b = await bgNow(); return others.includes(b?.path) && showing(b, b.path); }, 10000))) {
          const b = await bgNow();
          return [b?.path === mine.videoPath ? `the background stays on the vanished file (${J(b)}: an error, nothing shown)` : `the background isn't on another library video (${J(b)})`];
        }
        return [];
      } finally { await dropCopy(box.mine); }
    });

    await setSettings({ Morphs: true });
  } catch (e) {
    results.push({ name: "setup", v: [e.message] });
    console.log(`ERROR setup: ${e.message}`);
  }
  const fail = results.filter((r) => r.v.length).length;
  console.log(`SETTINGS pass=${results.length - fail} fail=${fail}`);
  fs.writeFileSync(path.join(OUT, "settings.json"), J(results, null, 1));
  app.exit(fail ? 1 : 0);
});
