// App logo probe — `scripts/test-ui-matrix.sh --probe probe-logo.js` (the matrix's hermetic stack): the logo in the app
// (app/ui/src/components/Logo.tsx) in its three places, the top bar's left end, the Library's welcome
// (components/Welcome.tsx) and Settings' About section (views/Settings.tsx).
//   logo:topbar:<w>     761 / 790 px: no logo (the fullest bar needs its room), the bar one row.
//                       600 / 720 / 750 px: below 761 px the bar wraps in whole rows of one height (--row, 36 px): every control in
//                       it is that tall, the tabs' top and height and the bar's top are the same on Library, Browse and Settings
//                       (≤ 0.25 px), the bar's height is rows × row + its gaps and padding on every tab, nothing runs past its edge
//   logo:topbar:glide:grow / :shrink  340 px on Settings (the status takes a row of its own there; the page with the debug bridge sets its
//                       words): they coming adds that row and their going takes it, and the bar's height glides on the soft spring
//                       (per frame: no one-frame jump of the row, 5+ in-between heights, settled within 1.1 s, nothing left running)
//   logo:topbar:glide:grow:off / :shrink:off  the same with motion off: the bar never glides (its two heights only), the words fade
//                       in their row (in, or out before the row goes), never shown without it
//   logo:topbar:glide:wide  800 px: the words coming change nothing about the bar (56 px, one height)
//   logo:topbar:720:full  720 px with Undo (a trashed item) and Stop (a wallpaper playing) shown: the same on the three tabs
//                       800 / 840 / 1100 / 1400 px: the logo is the top bar's first thing, at its left padding, 24 px, centred on the
//                       tabs, the bar one row; from the page's first frame on and across the three tabs neither it nor the
//                       tabs move on the page (no layout shift); on each tab it keeps its place beside the tabs, and the bar's top
//                       and height and the tabs' and logo's tops are the same on Library, Browse and Settings (≤ 0.25 px)
//   logo:welcome        Settings → Welcome page → Show: the welcome's logo above its title, centred on it, 64 px
//   logo:about          Settings → About (at Basic): the logo, the name, the version (app/ui/package.json's), the licence
//                       (GPL v3) and Source code, whose button opens the repository's page (POST /open, stubbed here)
//   logo:crisp:<1x|2x>  the page at a device scale of 1 and 2: every logo lies on whole device pixels (position and size) and
//                       draws the vector picture (an SVG), so neither scale blurs it. Close-ups logo-crisp-<n>x-*.png
//   logo:theme          a light theme (Catppuccin Latte) picked in Settings: every logo turns Lavender at once, a dark one
//                       (Catppuccin Mocha) back to Night (the installed icon's), no reload; a reload keeps it
//   logo:glow           Glow effects on: each logo's halo is the theme's accent; off (no-glow): no accent halo, the depth stays
//   logo:bgLive         the live wallpaper behind every tab (bg-live): each logo still drawn whole, with its depth shadow
//   logo:searchOpen:<mode>  on / off, 840 px: the folded search opened gives the logo's room to the bar (the logo fades out
//                       where it stands, the tabs take its place: glide with motion on), so a query held over a blur keeps the
//                       field open; folded again (Escape) the logo fades back
//   logo:motion:<mode>  on / off / reduced: the welcome's logo comes in with its head (rises with motion on; fades in place
//                       with motion off, motion-off.js), and a tab switch never moves the top bar's logo
// Screenshots: <LIASCAPE_OUT>/logo-*.png. Exit 1 on any FAIL. LIASCAPE_ONLY = a regex over the cell names.
const { app, BrowserWindow } = require("electron");
const { cellGate } = require("./thermal-gate"); // each cell waits while the system SSD is hot (test-ui-matrix.sh). Guard: scripts/test-lock-thermal.sh
const fs = require("fs");
const path = require("path");
const { SAMPLE, judge, brief } = require("./motion-off");

const E = process.env;
const U = E.LIASCAPE_URL;
const { withToken, authHeaders } = require("./api-auth"); // the backend's API token (.claude/rules/backend/api.md § Security)
const OUT = E.LIASCAPE_OUT;
const ONLY = require("./cell-filter")(E); // --only, and on a parallel stack its share of the cells (cell-filter.js)
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const J = JSON.stringify;
const VERSION = JSON.parse(fs.readFileSync(path.join(__dirname, "../ui/package.json"), "utf8")).version;
const REPO = "https://github.com/Kryxzort/liascape";
// the two pictures differ in their tile's colour (app/icon/generate.py): Night's #3a3352, Lavender's #b48fd0
const VARIANT = `((e) => { const b = getComputedStyle(e).backgroundImage;
  return /b48fd0/i.test(b) ? "lavender" : /3a3352/i.test(b) ? "night" : b === "none" ? "none" : "other"; })`;
app.setPath("userData", path.join(OUT, "electron-user-data"));

async function http(method, p, body) {
  try {
    const r = await fetch(U + p, { method, headers: authHeaders({ "Content-Type": "application/json" }), body: body === undefined ? undefined : J(body) });
    let json = null; try { json = await r.json(); } catch { /* empty */ }
    return { status: r.status, json };
  } catch (e) { return { status: 0, json: null, error: e.message }; }
}
// the wrapped top bar (below 761 px) as rows: its flow items (the pills and the refresh chip sit in the bar's own rows), their
// heights, how many rows they make and the height those rows add up to
const BAR = `const tb = document.querySelector(".topbar"), r = tb.getBoundingClientRect(), cs = getComputedStyle(tb), t = tb.querySelector(":scope > .tabs").getBoundingClientRect();
  const kids = [...tb.querySelectorAll(":scope > *, :scope .pill-strip > .pill, :scope > .pills > .mini")].filter((e) => e.getClientRects().length && getComputedStyle(e).position !== "absolute" && getComputedStyle(e).display !== "contents");
  const tops = []; for (const e of kids) { const y = e.getBoundingClientRect().top; if (!tops.some((x) => Math.abs(x - y) < 1)) tops.push(y); }
  const row = t.height, rows = tops.length, pad = parseFloat(cs.paddingTop) + parseFloat(cs.paddingBottom) + parseFloat(cs.borderBottomWidth);
  return { W: innerWidth, top: r.top, h: r.height, tabs: t.top, tabsH: t.height, rows, rowVar: parseFloat(cs.getPropertyValue("--row")),
    want: pad + rows * row + (rows - 1) * parseFloat(cs.rowGap),
    off: kids.filter((e) => Math.abs(e.getBoundingClientRect().height - row) > 0.25).map((e) => e.className.toString().split(" ")[0] + ":" + e.getBoundingClientRect().height.toFixed(1)),
    clipped: tb.scrollWidth > tb.clientWidth }`;
// the wrapped bar's row height (index.css `.topbar { --row }`, a whole pixel above the tallest control's): checked against this, not
// only against what the page reports, or a --row and every control that shrank together would agree and pass
const ROW_PX = 36;
// one wrapped bar over the three tabs: the first row (the tabs) and the bar's top never move, every row is one height, the bar is
// its rows tall, and two tabs with as many rows are as tall. `need`: controls (selectors in the bar, besides the tabs, always) that must be drawn on every
// tab, else the bar measured is not the fullest one and the cell proved nothing (BAR leaves out what has no box)
async function narrowBar(at, v, need = []) {
  const seen = {};
  let ref = null;
  for (const t of ["Library", "Browse", "Settings", "Library"]) {
    if (!(await tab(t))) { v.push(`no ${t} tab`); continue; }
    await sleep(700);
    for (const sel of [".topbar > .tabs", ...need]) {
      if (!(await isDrawn(sel))) v.push(`${t}: ${sel} is not drawn in the bar — proved nothing`);
    }
    // every tab control itself, not only its container: a hidden or clipped one is clicked all the same
    for (const name of ["Library", "Browse", "Settings"]) {
      if (!(await tabSeen(name))) v.push(`${t}: the ${name} tab is not drawn and visible in the bar — proved nothing`);
    }
    for (const sel of need) {
      if (!(await seenIn(sel))) v.push(`${t}: ${sel} has no visible area in the bar — proved nothing`);
    }
    const r = await js(BAR);
    console.log(`        ${at} ${t}: ${J(r)}`);
    seen[t] = r; ref ??= r;
    if (r.clipped) v.push(`${t}: the bar's content runs past its edge`);
    // the row's height on its own, not only as measured: rows of one wrong height would otherwise agree with each other
    if (!(Math.abs(r.rowVar - ROW_PX) <= 0.25)) v.push(`${t}: the bar's --row is ${r.rowVar} px, want ${ROW_PX}`);
    if (!(Math.abs(r.tabsH - r.rowVar) <= 0.25)) v.push(`${t}: a row is ${r.tabsH.toFixed(2)} px, want the bar's --row (${r.rowVar})`);
    if (r.off.length) v.push(`${t}: not every control is one row tall (${r.off.join(", ")} against ${r.tabsH.toFixed(2)})`);
    if (Math.abs(r.h - r.want) > 0.5) v.push(`${t}: the bar is ${r.h.toFixed(2)} px tall, ${r.rows} rows make ${r.want.toFixed(2)}`);
    for (const [k, what] of [["top", "the bar's top"], ["tabs", "the tabs' top (the first row's height)"], ["tabsH", "the tabs' height (a row's)"]])
      if (Math.abs(r[k] - ref[k]) > 0.25) v.push(`${t}: ${what} moved with the tab (${ref[k].toFixed(2)} → ${r[k].toFixed(2)})`);
    for (const o of Object.values(seen)) if (o !== r && o.rows === r.rows && Math.abs(o.h - r.h) > 0.25) v.push(`${t}: ${r.rows} rows are ${r.h.toFixed(2)} px here, ${o.h.toFixed(2)} on another tab`);
    await shot(`topbar-${at.replace(/\W+/g, "-")}-${t.toLowerCase()}`);
  }
  return Object.values(seen);
}
async function waitFor(pred, ms = 8000, step = 100) {
  const end = Date.now() + ms;
  while (Date.now() < end) { try { if (await pred()) return true; } catch { /* retry */ } await sleep(step); }
  return false;
}
const getSettings = async () => (await http("GET", "/settings")).json ?? {};
const setSettings = async (patch) => http("POST", "/settings", { ...(await getSettings()), ...patch });

let win;
// every step has its own ceiling: a hung page step fails its cell instead of holding the test lock
const within = (p, ms, what) => Promise.race([p, new Promise((_, no) => setTimeout(() => no(new Error(`${what}: no answer in ${ms / 1000} s`)), ms))]);
const js = (code) => within(win.webContents.executeJavaScript(`(async () => { ${code} })()`), 30000, "page script");
function dbg() { const d = win.webContents.debugger; if (!d.isAttached()) d.attach("1.3"); return d; }
async function reducedMotion(on) {
  await within(dbg().sendCommand("Emulation.setEmulatedMedia", { features: [{ name: "prefers-reduced-motion", value: on ? "reduce" : "" }] }), 10000, "reduced motion");
}
async function shot(name) { const img = await win.webContents.capturePage(); fs.writeFileSync(path.join(OUT, `logo-${name}.png`), img.toPNG()); }
// a close-up at the page's device scale (CDP's screenshot follows the emulated scale; capturePage doesn't)
async function closeUp(name, sel, pad = 12) {
  const b = await js(`const e = document.querySelector(${J(sel)}); if (!e) return null; e.scrollIntoView({ block: "center" }); await new Promise((r) => setTimeout(r, 300));
    const r = e.getBoundingClientRect(); return { x: r.x, y: r.y, w: r.width, h: r.height }`);
  if (!b) return;
  const x = Math.max(0, b.x - pad), y = Math.max(0, b.y - pad);
  const r = await within(dbg().sendCommand("Page.captureScreenshot", { format: "png", clip: { x, y, width: b.w + 2 * pad, height: b.h + 2 * pad, scale: 1 } }), 10000, "close-up");
  fs.writeFileSync(path.join(OUT, `logo-${name}.png`), Buffer.from(r.data, "base64"));
}
// painted: it has a box, isn't visibility:hidden (display:none leaves no box) and no opacity:0 on it or above
const isDrawn = (sel) => js(`const e = document.querySelector(${J(sel)}); if (!e || !e.getClientRects().length || getComputedStyle(e).visibility !== "visible") return false;
  for (let x = e; x && x.nodeType === 1; x = x.parentElement) if (+getComputedStyle(x).opacity === 0) return false; // invisible through itself or an ancestor
  return true`);
// visible area: its box intersected with every ancestor that clips (overflow not visible) is not empty
const SEEN = `const seen = (e) => {
  if (!e || !e.getClientRects().length || getComputedStyle(e).visibility !== "visible") return false;
  let r = e.getBoundingClientRect(), l = r.left, t = r.top, rr = r.right, b = r.bottom;
  for (let a = e.parentElement; a; a = a.parentElement) {
    const c = getComputedStyle(a);
    if (+c.opacity === 0) return false;
    if (c.overflowX === "visible" && c.overflowY === "visible") continue;
    const q = a.getBoundingClientRect();
    if (c.overflowX !== "visible") { l = Math.max(l, q.left); rr = Math.min(rr, q.right); }
    if (c.overflowY !== "visible") { t = Math.max(t, q.top); b = Math.min(b, q.bottom); }
  }
  return rr - l > 0.5 && b - t > 0.5;
};`;
const seenIn = (sel) => js(`${SEEN} return seen(document.querySelector(${J(sel)}))`);
const tabSeen = (name) => js(`${SEEN} return seen([...document.querySelectorAll(".topbar .tab")].find((x) => x.textContent.trim() === ${J(name)}))`);
const shown = (sel) => js(`const e = document.querySelector(${J(sel)}); return !!e && e.getClientRects().length > 0`);
const click = (sel) => js(`const e = document.querySelector(${J(sel)}); if (!e) return false; e.click(); return true`);
const tab = (name) => js(`const t = [...document.querySelectorAll(".tab")].find((x) => x.textContent.trim() === ${J(name)}); t?.click(); return !!t`);
async function resize(w, h) {
  win.setContentSize(w, h);
  for (let i = 0; i < 30; i++) { const [cw, ch] = await js(`return [innerWidth, innerHeight]`); if (cw === w && ch === h) break; await sleep(50); }
  await sleep(400);
}
async function load() {
  await win.loadURL(withToken(U + "/"));
  await waitFor(() => js(`return !!document.querySelector(".tab")`), 10000);
  await tab("Library");
  await waitFor(() => js(`return !!document.querySelector(".lib-scroll .card.lib, [data-welcome]")`), 10000);
}
const toSettings = async () => { await tab("Settings"); return waitFor(() => shown("[data-show-welcome]"), 8000); };
const toWelcome = async () => { await toSettings(); await click("[data-show-welcome]"); return waitFor(() => shown("[data-welcome] [data-logo]"), 4000); };
const toAbout = async () => {
  await toSettings();
  const ok = await waitFor(() => shown('[data-section="about"]'), 4000);
  // its cascade in (index.css .ssection, the last section's delay the longest) played out: the section at rest
  if (ok) await js(`const s = document.querySelector('[data-section="about"]'); s.scrollIntoView({ block: "center" });
    await Promise.race([Promise.all(s.getAnimations({ subtree: true }).filter((a) => isFinite(a.effect?.getComputedTiming().endTime)).map((a) => a.finished.catch(() => {}))),
      new Promise((r) => setTimeout(r, 3000))]); return true`);
  await sleep(300);
  return ok;
};
const noMotionIs = (want) => waitFor(async () => (await js(`return document.documentElement.classList.contains("no-motion")`)) === want, 5000);
// one logo's box, its picture and its shadow; null when it isn't drawn (no box, or a box left unpainted by visibility)
const logoAt = (sel) => js(`const e = document.querySelector(${J(sel)}); if (!e || !e.getClientRects().length) return null;
  const r = e.getBoundingClientRect(), cs = getComputedStyle(e);
  if (cs.visibility !== "visible") return null;
  let op = 1; for (let x = e; x && x.nodeType === 1; x = x.parentElement) op *= +getComputedStyle(x).opacity;
  return { x: r.x, y: r.y, w: r.width, h: r.height, r: r.right, b: r.bottom, op: +op.toFixed(3), shadow: cs.boxShadow, variant: ${VARIANT}(e),
    svg: /^url\\("data:image\\/svg\\+xml/.test(cs.backgroundImage), size: cs.backgroundSize, label: e.getAttribute("aria-label"), role: e.getAttribute("role") }`);
// the theme's accent as the page resolves it (rgb())
const accent = () => js(`const p = document.createElement("span"); p.style.color = getComputedStyle(document.documentElement).getPropertyValue("--accent").trim();
  document.body.append(p); const c = getComputedStyle(p).color; p.remove(); return c`);
// CDP Fetch: the page's POST /open answered here, its body kept (nothing reaches the backend's opener)
let opened = null;
function onDebuggerMessage(_e, method, params) {
  if (method !== "Fetch.requestPaused") return;
  const d = win.webContents.debugger;
  if (new URL(params.request.url).pathname !== "/open") {
    d.sendCommand("Fetch.continueRequest", { requestId: params.requestId }).catch(() => {}); return;
  }
  try { opened = JSON.parse(params.request.postData ?? "null"); } catch { opened = params.request.postData ?? null; }
  d.sendCommand("Fetch.fulfillRequest", { requestId: params.requestId, responseCode: 200,
    responseHeaders: [{ name: "Content-Type", value: "application/json" }], body: Buffer.from(J({ ok: true })).toString("base64") }).catch(() => {});
}
const TOPBAR = '.topbar > [data-logo="topbar"]', WELCOME = '[data-welcome] [data-logo="welcome"]', ABOUT = '[data-section="about"] [data-logo="about"]';

app.whenReady().then(async () => {
  setTimeout(() => { console.log("FAIL  the probe ran past 15 minutes"); app.exit(1); }, 15 * 60 * 1000).unref?.();
  win = new BrowserWindow({ show: true, width: 1400, height: 900, webPreferences: { backgroundThrottling: false } });
  win.focus();
  win.webContents.debugger.on("message", onDebuggerMessage);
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
  };
  try {
    await setSettings({ settingsLevel: "basic", morphs: true, glows: true, liveWallpaperBehindAllTabs: false, theme: "Catppuccin Mocha" });
    await load(); // a page first: the debugger needs one

    // below 800 px the fullest bar (Undo, Stop, the folded search: probe-filters search:worst:*) needs the logo's room
    for (const w of [761, 790]) {
      await cell(`logo:topbar:${w}`, async () => {
        await resize(w, 800);
        await load();
        const r = await js(`const l = document.querySelector(${J(TOPBAR)}), tb = document.querySelector(".topbar");
          const mids = [...tb.children].filter((e) => e.getClientRects().length && getComputedStyle(e).position !== "absolute").map((e) => { const r = e.getBoundingClientRect(); return r.top + r.height / 2; });
          return { inDom: !!l, drawn: !!l && l.getClientRects().length > 0, spread: Math.max(...mids) - Math.min(...mids), W: innerWidth }`);
        const v = [];
        // the window manager-less Xvfb lands a px or so off the asked size (probe-filters search:fold): judged at the page's own
        if (r.W >= 800) return [`the window is ${r.W} px wide (asked ${w}) — proved nothing`];
        if (!r.inDom) v.push("the top bar has no logo in its markup at all — proved nothing");
        else if (r.drawn) v.push(`the logo still shows at ${w} px (want it gone below 800 px)`);
        if (r.spread > 4) v.push(`the top bar wraps at ${w} px`);
        await shot(`topbar-${w}-library`);
        return v;
      });
    }
    for (const w of [800, 840, 1100, 1400]) {
      await cell(`logo:topbar:${w}`, async () => {
        const v = [];
        await resize(w, 800);
        // from the page's first frame with a tab: the logo and the first tab per frame, until the library is in and settled
        await win.loadURL(withToken(U + "/"));
        const fr = await js(`return await new Promise((res) => { const out = []; const t0 = performance.now();
          const f = () => { const l = document.querySelector(${J(TOPBAR)}), t = document.querySelector(".tab");
            if (t) { const a = l?.getBoundingClientRect(), b = t.getBoundingClientRect(); out.push([Math.round(performance.now() - t0), a ? +a.x.toFixed(2) : null, a ? +a.y.toFixed(2) : null, +b.x.toFixed(2), +b.y.toFixed(2)]); }
            if (performance.now() - t0 < 2500) requestAnimationFrame(f); else res(out); };
          requestAnimationFrame(f); })`);
        if (!fr.length) return ["the top bar never showed a tab — proved nothing"];
        if (fr.some((f) => f[1] == null)) return [`no logo at the top bar's left end in ${fr.filter((f) => f[1] == null).length} of ${fr.length} frames`];
        const moved = fr.filter((f, i) => i && (Math.abs(f[1] - fr[0][1]) > 0.01 || Math.abs(f[2] - fr[0][2]) > 0.01 || Math.abs(f[3] - fr[0][3]) > 0.01 || Math.abs(f[4] - fr[0][4]) > 0.01));
        if (moved.length) v.push(`the logo or the tabs moved after the first frame (${J(fr[0])} → ${J(moved[0])}, ${moved.length} frames)`);
        const at = await js(`const tb = document.querySelector(".topbar"), l = document.querySelector(${J(TOPBAR)}), tabs = document.querySelector(".topbar > .tabs");
          const pl = parseFloat(getComputedStyle(tb).paddingLeft), tr = tb.getBoundingClientRect(), a = l.getBoundingClientRect(), b = tabs.getBoundingClientRect();
          const mids = [...tb.children].filter((e) => e.getClientRects().length && getComputedStyle(e).position !== "absolute").map((e) => { const r = e.getBoundingClientRect(); return r.top + r.height / 2; });
          return { first: tb.firstElementChild === l, left: a.x - tr.x - pl, w: a.width, h: a.height, mid: a.y + a.height / 2 - (b.y + b.height / 2), gap: b.x - a.right, spread: Math.max(...mids) - Math.min(...mids) }`);
        console.log(`        ${w} px: ${J(at)}`);
        if (!at.first) v.push("the logo isn't the top bar's first child");
        if (Math.abs(at.left) > 0.5) v.push(`the logo sits ${at.left.toFixed(1)} px off the bar's left padding`);
        if (at.w !== 24 || at.h !== 24) v.push(`the logo is ${at.w}×${at.h} px (want 24×24)`);
        if (Math.abs(at.mid) > 0.5) v.push(`the logo's centre is ${at.mid.toFixed(2)} px off the tabs'`);
        if (at.gap < 4) v.push(`the logo is ${at.gap.toFixed(1)} px from the tabs`);
        if (at.spread > 4) v.push(`the top bar wraps (${at.spread.toFixed(1)} px between its rows' middles)`);
        // across the tabs: the logo keeps its place beside the tabs, and the row, the tabs and the logo keep their top
        // and height (one row height on every page)
        const ref = await logoAt(TOPBAR);
        const beside = () => js(`const a = document.querySelector(${J(TOPBAR)}).getBoundingClientRect(), b = document.querySelector(".topbar > .tabs").getBoundingClientRect();
          return { mid: a.y + a.height / 2 - (b.y + b.height / 2), gap: b.x - a.right }`);
        const gap0 = (await beside()).gap;
        // the row's own box and what sits in it, to the sub-pixel: a tab switch moves none of them
        const row = () => js(`const tb = document.querySelector(".topbar"), r = tb.getBoundingClientRect(), t = document.querySelector(".topbar > .tabs").getBoundingClientRect(), l = document.querySelector(${J(TOPBAR)}).getBoundingClientRect();
          return { top: r.top, h: r.height, tabs: t.top, logo: l.top }`);
        const row0 = await row();
        for (const t of ["Browse", "Settings", "Library"]) {
          await tab(t); await sleep(700);
          const now = await logoAt(TOPBAR);
          if (!now) { v.push(`${t}: no logo in the top bar`); continue; }
          const b = await beside();
          if (Math.abs(now.x - ref.x) > 0.01) v.push(`${t}: the logo moved sideways (${ref.x} → ${now.x})`);
          if (Math.abs(b.mid) > 0.5) v.push(`${t}: the logo's centre is ${b.mid.toFixed(2)} px off the tabs'`);
          if (Math.abs(b.gap - gap0) > 0.01) v.push(`${t}: the tabs moved beside the logo (gap ${gap0} → ${b.gap})`);
          const r = await row();
          for (const [k, what] of [["top", "the bar's top"], ["h", "the bar's height"], ["tabs", "the tabs' top"], ["logo", "the logo's top"]])
            if (Math.abs(r[k] - row0[k]) > 0.25) v.push(`${t}: ${what} moved with the tab (${row0[k].toFixed(2)} → ${r[k].toFixed(2)})`);
          await shot(`topbar-${w}-${t.toLowerCase()}`);
        }
        return v;
      });
    }
    // below 761 px the bar wraps in rows of one height (the logo is gone below 800 px): a tab switch moves neither the tabs nor
    // the bar's top, and the bar is as tall as its rows. 750 px: Settings' level switch still fits beside the tabs
    for (const w of [600, 720, 750]) {
      await cell(`logo:topbar:${w}`, async () => {
        const v = [];
        await resize(w, 800);
        await load();
        const r0 = await js(BAR);
        if (Math.abs(r0.W - w) > 3) return [`the window is ${r0.W} px wide (asked ${w}) — proved nothing`];
        const all = await narrowBar(`${w} px`, v);
        if (!all.some((r) => r.rows > 1)) v.push(`the bar never wrapped at ${w} px — proved nothing`);
        return v;
      });
    }
    // the status slot's words coming and going below 761 px add and take a whole row of the wrapped bar: the bar's height glides
    // over it on the soft spring (app/ui/src/hooks/useTopbarGlide.ts); motion off, the words fade in their row and the bar steps
    // once, after them; from 761 px the bar keeps its one height. The page with the liascapeDbg bridge sets the words
    // (a status message, "" clears it), on Settings (no Library hint of its own) at a width where they take a row of their own
    const GLIDE = { tab: "Settings", w: 340 };
    const loadDebug = async () => {
      await win.loadURL(withToken(U + "/") + "&debug");
      await waitFor(() => js(`return !!document.querySelector(".tab") && !!window.liascapeDbg`), 10000);
      await tab(GLIDE.tab); await sleep(700);
    };
    const WORDS_TEXT = "Applied: a status message with a few words in it";
    const barH = () => js(`return document.querySelector(".topbar").getBoundingClientRect().height`);
    const GL = { bar: ".topbar", layer: ".topbar > .status .st-layer" };
    // the bar's heights per frame while `act` runs (60 ms into a sample of `ms`)
    const barFrames = async (act, ms = 1300, mid = null) => {
      const sm = js(`return await ${SAMPLE(GL, ms)}`);
      await sleep(60); await js(act);
      if (mid) { await sleep(mid[0]); await shot(mid[1]); }
      return sm;
    };
    // the heights the bar showed from the change on (frame times, bar's box height)
    const hs = (fr) => fr.filter((f) => f[1] != null).map((f) => [f[0], f[5]]);
    for (const dir of ["grow", "shrink"]) {
      await cell(`logo:topbar:glide:${dir}`, async () => {
        const v = [];
        await resize(GLIDE.w, 800);
        await loadDebug();
        if (await js(`return document.documentElement.classList.contains("no-motion")`)) return ["motion is off — proved nothing"];
        const grow = dir === "grow";
        await js(`window.liascapeDbg.status(${J(grow ? "" : WORDS_TEXT)}); return true`); await sleep(900);
        const h0 = await barH();
        const fr = await barFrames(`window.liascapeDbg.status(${J(grow ? WORDS_TEXT : "")}); return true`, 1300, [70, `topbar-glide-${dir}-mid`]);
        const h1 = await barH();
        const d = h1 - h0;
        console.log(`        ${GLIDE.w} px ${GLIDE.tab}: ${h0.toFixed(1)} → ${h1.toFixed(1)} px`);
        if (Math.abs(d) < 20) return [`the words ${grow ? "gaining" : "losing"} didn't ${grow ? "add" : "take"} a row at ${GLIDE.w} px (${h0.toFixed(1)} → ${h1.toFixed(1)}) — proved nothing`];
        const h = hs(fr.bar);
        const start = h.findIndex((f) => Math.abs(f[1] - h0) > 0.5);
        if (start < 1) return [`the bar's height never moved in the sample (${h.slice(0, 4).map((f) => f[1].toFixed(1))}) — proved nothing`];
        const run = h.slice(start - 1);
        const steps = run.slice(1).map((f, i) => Math.abs(f[1] - run[i][1]));
        const big = Math.max(...steps);
        const mid = run.filter((f) => (f[1] - h0) * Math.sign(d) > 1 && (h1 - f[1]) * Math.sign(d) > 1).length;
        const settled = run.findIndex((f, i) => run.slice(i).every((g) => Math.abs(g[1] - h1) < 0.5));
        console.log(`        frames ${run.length}, in between ${mid}, biggest step ${big.toFixed(1)} px of ${Math.abs(d).toFixed(1)}, settled after ${settled < 0 ? "never" : run[settled][0] - run[0][0] + " ms"}`);
        console.log(`        heights: ${run.slice(0, 40).map((f) => f[1].toFixed(1)).join(" ")}`);
        if (big > Math.abs(d) * 0.6) v.push(`the bar jumped ${big.toFixed(1)} px in one frame (of ${Math.abs(d).toFixed(1)}): its row didn't glide`);
        if (mid < 5) v.push(`only ${mid} frames between the old height and the new (want a glide of 5+)`);
        if (settled < 0) v.push("the bar never settled at its new height");
        else if (run[settled][0] - run[0][0] > 1100) v.push(`the glide took ${run[settled][0] - run[0][0]} ms (the soft spring's is ~500)`);
        if (await js(`return document.querySelector(".topbar").getAnimations().length`)) v.push("an animation still runs on the bar after it settled");
        await shot(`topbar-glide-${dir}`);
        return v;
      });
    }
    // motion off (the toggle and the OS preference): the bar never glides: its height has two values and the step comes with the
    // row's words gone (they fade first, in their row), a coming in fades with the bar at its new height from its first frame
    for (const dir of ["grow", "shrink"]) {
      await cell(`logo:topbar:glide:${dir}:off`, async () => {
        const v = [];
        await setSettings({ morphs: false });
        try {
          await resize(GLIDE.w, 800);
          await loadDebug();
          if (!(await noMotionIs(true))) return [":root.no-motion isn't set — proved nothing"];
          const grow = dir === "grow";
          await js(`window.liascapeDbg.status(${J(grow ? "" : WORDS_TEXT)}); return true`); await sleep(900);
          const h0 = await barH();
          const fr = await barFrames(`window.liascapeDbg.status(${J(grow ? WORDS_TEXT : "")}); return true`, 900, [50, `topbar-glide-${dir}-off-mid`]);
          const h1 = await barH();
          if (Math.abs(h1 - h0) < 20) return [`the words didn't change the bar's height at ${GLIDE.w} px — proved nothing`];
          const hv = [...new Set(hs(fr.bar).map((f) => Math.round(f[1] * 2) / 2))];
          console.log(`        heights seen: ${J(hv)}, words ${brief(fr.layer)}`);
          if (hv.length > 2 || hv.some((x) => Math.abs(x - h0) > 0.6 && Math.abs(x - h1) > 0.6)) v.push(`the bar took heights between its two (${J(hv)}): a glide with motion off`);
          v.push(...judge(`motion off: the words ${grow ? "coming" : "going"}`, fr.layer, grow ? { appear: true, still: false } : { leave: true, still: false }));
          // the row is there while its words show (they fade in it, or out of it, and then the bar steps)
          const tall = Math.max(h0, h1);
          const short = fr.layer.filter((l, i) => l[1] != null && l[1] > 0.02 && fr.bar[i][1] != null && Math.abs(fr.bar[i][5] - tall) > 0.6).length;
          if (short) v.push(`${short} frames showed words in a bar without their row`);
          if (await js(`return document.querySelector(".topbar").getAnimations().length`)) v.push("an animation runs on the bar with motion off");
        } finally { await setSettings({ morphs: true }); }
        return v;
      });
    }
    // from 761 px the bar keeps its one height whatever the words do, and nothing plays on it
    await cell("logo:topbar:glide:wide", async () => {
      const v = [];
      await resize(800, 800);
      await loadDebug();
      await js(`window.liascapeDbg.status(""); return true`); await sleep(900);
      const h0 = await barH();
      const fr = await barFrames(`window.liascapeDbg.status(${J(WORDS_TEXT)}); return true`, 900);
      const text = await js(`return document.querySelector(".topbar > .status .st-layer:not(.out)")?.textContent ?? null`);
      if (text !== WORDS_TEXT) return [`the status slot reads ${J(text)}, want the words — proved nothing`];
      const hv = [...new Set(hs(fr.bar).map((f) => Math.round(f[1] * 4) / 4))];
      if (hv.length !== 1 || Math.abs(hv[0] - h0) > 0.01) v.push(`the bar's height changed at 800 px (${J(hv)} against ${h0})`);
      if (Math.abs(h0 - 56) > 0.01) v.push(`the bar is ${h0} px tall at 800 px (want 56)`);
      return v;
    });
    await resize(1400, 900);

    await cell("logo:welcome", async () => {
      const v = [];
      await load();
      if (!(await toWelcome())) return ["the welcome shows no logo ([data-welcome] [data-logo])"];
      await sleep(900);
      const a = await logoAt(WELCOME);
      const h2 = await js(`const r = document.querySelector("[data-welcome] .welcome-head h2").getBoundingClientRect(); return { x: r.x + r.width / 2, y: r.y }`);
      console.log(`        ${J({ ...a, shadow: undefined })}, title ${J(h2)}`);
      if (a.w !== 64 || a.h !== 64) v.push(`the welcome's logo is ${a.w}×${a.h} px (want 64×64)`);
      if (a.b > h2.y) v.push(`the logo isn't above the title (its bottom ${a.b}, the title's top ${h2.y})`);
      if (Math.abs(a.x + a.w / 2 - h2.x) > 1) v.push(`the logo isn't centred on the title (${(a.x + a.w / 2).toFixed(1)} vs ${h2.x.toFixed(1)})`);
      if (a.role !== "img" || a.label !== "Liascape") v.push(`the logo isn't an image named Liascape (role ${a.role}, label ${a.label})`);
      await shot("welcome");
      await click("[data-welcome-close]");
      return v;
    });

    await cell("logo:about", async () => {
      const v = [];
      await setSettings({ settingsLevel: "basic" });
      await load();
      if (!(await toAbout())) return ["Settings has no About section at Basic ([data-section=about])"];
      const a = await logoAt(ABOUT);
      if (!a) return ["the About section shows no logo"];
      if (a.w !== 48 || a.h !== 48) v.push(`About's logo is ${a.w}×${a.h} px (want 48×48)`);
      const r = await js(`const s = document.querySelector('[data-section="about"]');
        const row = (l) => [...s.querySelectorAll(".srow")].find((x) => x.querySelector(".slabel-row")?.firstChild?.textContent.trim() === l);
        const sec = [...document.querySelectorAll(".settings > .ssection, .settings .ssection")];
        return { name: s.querySelector("[data-about-name]")?.textContent.trim() ?? null, version: row("Version")?.querySelector(".sctl")?.textContent.trim() ?? null,
          licence: row("Licence")?.querySelector(".sctl")?.textContent.trim() ?? null, source: !!row("Source code")?.querySelector("button"),
          last: sec[sec.length - 1] === s }`);
      console.log(`        ${J(r)}`);
      if (r.name !== "Liascape") v.push(`About names ${J(r.name)} (want Liascape)`);
      if (!r.version || !r.version.startsWith(VERSION)) v.push(`the Version row says ${J(r.version)} (want app/ui/package.json's ${VERSION} first)`);
      if (!/GPL/.test(r.licence ?? "") || !/3/.test(r.licence ?? "")) v.push(`the Licence row says ${J(r.licence)} (want the GPL v3)`);
      if (!r.source) v.push("no Source code row with a button");
      if (!r.last) v.push("About isn't Settings' last section");
      await shot("about");
      await closeUp("about-close", '[data-section="about"]', 4);
      // its button opens the repository's page through the backend's opener (stubbed: nothing opens)
      opened = null;
      await dbg().sendCommand("Fetch.enable", { patterns: [{ urlPattern: "*/open*", requestStage: "Request" }] });
      try {
        await js(`const s = document.querySelector('[data-section="about"]'); [...s.querySelectorAll(".srow")].find((x) => x.querySelector(".slabel-row")?.firstChild?.textContent.trim() === "Source code").querySelector("button").click(); return true`);
        await waitFor(async () => opened != null, 3000);
      } finally { await dbg().sendCommand("Fetch.disable"); }
      if (opened?.url !== REPO) v.push(`Source code opened ${J(opened)} (want { url: ${J(REPO)} })`);
      return v;
    });

    for (const scale of [1, 2]) {
      await cell(`logo:crisp:${scale}x`, async () => {
        const v = [];
        await load();
        await dbg().sendCommand("Emulation.setDeviceMetricsOverride", { width: 1400, height: 900, deviceScaleFactor: scale, mobile: false });
        try {
          await sleep(500);
          const dpr = await js(`return devicePixelRatio`);
          if (Math.abs(dpr - scale) > 0.001) return [`the page's device scale is ${dpr} (want ${scale}) — proved nothing`];
          // Chromium snaps a box's painted edges to device pixels, so a whole size draws the picture at its own size; a
          // transform left on it or above it at rest isn't snapped (a half-pixel translate resamples the picture: blur)
          const whole = (n) => Math.abs(n * scale - Math.round(n * scale)) < 0.02;
          const check = async (where, sel) => {
            const a = await logoAt(sel);
            if (!a) { v.push(`${where}: no logo`); return; }
            if (!a.svg) v.push(`${where}: the logo doesn't draw the vector picture (an SVG)`);
            if (a.size !== "100% 100%") v.push(`${where}: the picture is sized ${a.size} (want 100% 100%: the box)`);
            for (const [k, n] of Object.entries({ w: a.w, h: a.h })) if (!whole(n)) v.push(`${where}: its ${k} ${n} isn't whole device pixels at ${scale}x`);
            // a whole-device-pixel move (the identity a finished animation's fill leaves) resamples nothing
            const tf = await js(`const out = [], dpr = devicePixelRatio, whole = (n) => Math.abs(n * dpr - Math.round(n * dpr)) < 0.02;
              for (let e = document.querySelector(${J(sel)}); e && e.nodeType === 1; e = e.parentElement) {
                const cs = getComputedStyle(e);
                for (const p of ["transform", "translate", "scale", "rotate"]) {
                  if (cs[p] === "none") continue;
                  if (p === "transform") { const m = new DOMMatrixReadOnly(cs.transform); if (m.is2D && m.a === 1 && m.b === 0 && m.c === 0 && m.d === 1 && whole(m.e) && whole(m.f)) continue; }
                  if (p === "translate" && cs.translate.split(" ").every((x) => whole(parseFloat(x)))) continue;
                  out.push((e.className || e.tagName) + " " + p + ": " + cs[p]);
                } }
              return out`);
            if (tf.length) v.push(`${where}: a transform at rest on it or above it (${tf.join("; ")})`);
          };
          await check("the top bar", TOPBAR);
          await closeUp(`crisp-${scale}x-topbar`, TOPBAR);
          if (await toWelcome()) { await sleep(900); await check("the welcome", WELCOME); await closeUp(`crisp-${scale}x-welcome`, WELCOME); await click("[data-welcome-close]"); }
          else v.push("the welcome shows no logo");
          if (await toAbout()) { await check("About", ABOUT); await closeUp(`crisp-${scale}x-about`, ABOUT); } else v.push("no About section");
        } finally { await dbg().sendCommand("Emulation.clearDeviceMetricsOverride"); }
        return v;
      });
    }

    await cell("logo:theme", async () => {
      const v = [];
      await setSettings({ theme: "Catppuccin Mocha" });
      await load();
      if (!(await toAbout())) return ["no About section"];
      const pick = async (name) => {
        await js(`const r = [...document.querySelectorAll(".settings .srow")].find((x) => x.querySelector(".slabel-row")?.firstChild?.textContent.trim() === "Theme");
          r.querySelector("button.sel").click(); return true`);
        await waitFor(() => shown(".sel-pop .sel-opt"), 3000);
        await js(`[...document.querySelectorAll(".sel-pop .sel-opt")].find((o) => o.textContent.trim() === ${J(name)})?.click(); return true`);
        await sleep(400);
      };
      const all = async () => ({ topbar: (await logoAt(TOPBAR))?.variant ?? null, about: (await logoAt(ABOUT))?.variant ?? null,
        light: await js(`return document.documentElement.classList.contains("theme-light")`) });
      const dark0 = await all();
      if (dark0.topbar !== "night" || dark0.about !== "night") v.push(`Mocha: ${J(dark0)} (want Night everywhere)`);
      await pick("Catppuccin Latte");
      const light = await all();
      console.log(`        Latte: ${J(light)}`);
      if (light.topbar !== "lavender" || light.about !== "lavender" || !light.light) v.push(`Latte picked: ${J(light)} (want Lavender everywhere, :root.theme-light)`);
      await shot("theme-latte");
      await load(); await toWelcome(); await sleep(700);
      const re = { topbar: (await logoAt(TOPBAR))?.variant ?? null, welcome: (await logoAt(WELCOME))?.variant ?? null };
      if (re.topbar !== "lavender" || re.welcome !== "lavender") v.push(`Latte after a reload: ${J(re)} (want Lavender)`);
      await shot("theme-latte-welcome");
      await click("[data-welcome-close]");
      await toAbout();
      await pick("Catppuccin Mocha");
      const dark = await all();
      if (dark.topbar !== "night" || dark.about !== "night" || dark.light) v.push(`Mocha picked again: ${J(dark)} (want Night everywhere, no theme-light)`);
      await setSettings({ theme: "Catppuccin Mocha" });
      return v;
    });

    await cell("logo:glow", async () => {
      const v = [];
      const look = async () => {
        await load();
        const out = { topbar: await logoAt(TOPBAR) };
        if (await toWelcome()) { await sleep(900); out.welcome = await logoAt(WELCOME); await click("[data-welcome-close]"); }
        if (await toAbout()) out.about = await logoAt(ABOUT);
        return out;
      };
      await setSettings({ glows: true });
      const acc = await accent();
      const on = await look();
      await shot("glow-on");
      await setSettings({ glows: false });
      const off = await look();
      await shot("glow-off");
      await setSettings({ glows: true });
      for (const k of ["topbar", "welcome", "about"]) {
        if (!on[k] || !off[k]) { v.push(`${k}: no logo (glow on ${!!on[k]}, off ${!!off[k]})`); continue; }
        console.log(`        ${k}: on ${on[k].shadow} | off ${off[k].shadow}`);
        if (!on[k].shadow.includes(acc)) v.push(`${k}: no accent halo with glows on (${on[k].shadow}, accent ${acc})`);
        if (off[k].shadow.includes(acc)) v.push(`${k}: the accent halo stays under no-glow (${off[k].shadow})`);
        if (k !== "topbar" && (off[k].shadow === "none" || !off[k].shadow)) v.push(`${k}: no-glow took its depth shadow too`);
      }
      return v;
    });

    await cell("logo:bgLive", async () => {
      const v = [];
      await setSettings({ liveWallpaperBehindAllTabs: true });
      try {
        await load();
        if (!(await waitFor(() => js(`return document.documentElement.classList.contains("bg-live")`), 5000))) return [":root.bg-live never set — proved nothing"];
        const out = { topbar: await logoAt(TOPBAR) };
        await shot("bglive-library");
        if (await toWelcome()) { await sleep(900); out.welcome = await logoAt(WELCOME); await shot("bglive-welcome"); await click("[data-welcome-close]"); }
        if (await toAbout()) { out.about = await logoAt(ABOUT); await shot("bglive-about"); }
        for (const k of ["topbar", "welcome", "about"]) {
          const a = out[k];
          if (!a) { v.push(`${k}: no logo over the live wallpaper`); continue; }
          if (a.op < 0.99) v.push(`${k}: the logo shows at opacity ${a.op}`);
          if (a.variant !== "night") v.push(`${k}: the logo draws ${a.variant}`);
          if (k !== "topbar" && (!a.shadow || a.shadow === "none")) v.push(`${k}: no depth shadow over the wallpaper`);
        }
      } finally { await setSettings({ liveWallpaperBehindAllTabs: false }); }
      return v;
    });

    // the folded search opened where the bar is short of room (840 px): the logo gives the room up, so a query typed there
    // stays open after a blur (probe-filters search:keep); it fades out in place while the tabs glide over its place (motion
    // off: it fades, the tabs step), and comes back the same way when the search folds
    for (const mode of ["on", "off"]) {
      await cell(`logo:searchOpen:${mode}`, async () => {
        const v = [];
        await setSettings({ morphs: mode === "on" });
        try {
          await resize(840, 800);
          await load();
          if (!(await noMotionIs(mode !== "on"))) return [`:root.no-motion doesn't match motion ${mode} — proved nothing`];
          if (!(await shown(".topbar .tsearch[data-folded] .ts-btn"))) return ["the search isn't folded at 840 px — proved nothing"];
          const S = { logo: TOPBAR, tab: ".topbar > .tabs" };
          const open = await js(`const s = ${SAMPLE(S, 700)}; document.querySelector(".topbar .tsearch .ts-btn").click(); return await s`);
          console.log(`        open: logo ${brief(open.logo)}, tabs ${brief(open.tab)}`);
          const xs = (fr) => [...new Set(fr.filter((f) => f[1] != null).map((f) => f[2]))];
          const end = await js(`const l = document.querySelector(${J(TOPBAR)}).getBoundingClientRect(), t = document.querySelector(".topbar > .tabs").getBoundingClientRect();
            return { op: +getComputedStyle(document.querySelector(${J(TOPBAR)})).opacity, logoX: l.x, tabX: t.x }`);
          if (end.op > 0.01) v.push(`the search open at 840 px: the logo still shows (opacity ${end.op})`);
          if (Math.abs(end.tabX - end.logoX) > 0.5) v.push(`the search open at 840 px: the tabs start at ${end.tabX} (want the logo's place, ${end.logoX}: its room given up)`);
          if (mode === "on") {
            if (!open.logo.some((f) => f[1] != null && f[1] > 0.05 && f[1] < 0.95)) v.push("motion on: the logo left without fading");
            if (xs(open.tab).length < 4) v.push(`motion on: the tabs didn't glide into the logo's place (${J(xs(open.tab).slice(0, 6))})`);
          } else v.push(...judge(`motion ${mode}: the logo leaving`, open.logo, { leave: true }));
          await shot(`search-open-${mode}`);
          // a query held over a blur keeps the field open (the room is there), the logo still away
          await js(`const i = document.querySelector(".topbar .tsearch input.search"); Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value").set.call(i, "k1");
            i.dispatchEvent(new Event("input", { bubbles: true })); await new Promise((r) => setTimeout(r, 300)); i.blur(); await new Promise((r) => setTimeout(r, 500)); return true`);
          // the state and what the user sees: the field drawn open, wide enough to read, holding the query
          const kept = await js(`const b = document.querySelector(".topbar .tsearch"), i = b.querySelector("input.search"), cs = getComputedStyle(i), r = i.getBoundingClientRect();
            return { open: b.hasAttribute("data-open"), folded: b.hasAttribute("data-folded"), vis: cs.visibility, op: +cs.opacity, w: r.width, value: i.value }`);
          if (!kept.open || kept.folded) v.push(`after a blur holding "k1" at 840 px the search ${kept.folded ? "folded" : "closed"} (want open: the logo's room keeps it)`);
          if (kept.vis !== "visible" || kept.op < 0.99 || kept.w < 100 || kept.value !== "k1")
            v.push(`after the blur the field isn't shown open: ${J(kept)} (want visible, opaque, ≥ 100 px, reading "k1")`);
          // Escape clears and folds it: the logo comes back
          const back = await js(`const s = ${SAMPLE(S, 700)}; const i = document.querySelector(".topbar .tsearch input.search"); i.focus();
            i.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true })); return await s`);
          console.log(`        back: logo ${brief(back.logo)}`);
          const after = await logoAt(TOPBAR);
          if (!after || after.op < 0.99) v.push(`the search folded again: the logo ${after ? `shows at opacity ${after.op}` : "is gone"}`);
          if (mode === "on") { if (!back.logo.some((f) => f[1] != null && f[1] > 0.05 && f[1] < 0.95)) v.push("motion on: the logo came back without fading"); }
          else v.push(...judge(`motion ${mode}: the logo coming back`, back.logo, { appear: true }));
        } finally { await setSettings({ morphs: true }); await resize(1400, 900); }
        return v;
      });
    }

    for (const mode of ["on", "off", "reduced"]) {
      await cell(`logo:motion:${mode}`, async () => {
        const v = [];
        await setSettings({ morphs: mode !== "off" }); await reducedMotion(mode === "reduced");
        await load();
        if (!(await noMotionIs(mode !== "on"))) return [`:root.no-motion doesn't match motion ${mode} — proved nothing`];
        // a tab switch: the top bar's logo holds still (the page under it slides or fades)
        const sw = await js(`const s = ${SAMPLE({ logo: TOPBAR }, 700)}; [...document.querySelectorAll(".tab")].find((t) => t.textContent.trim() === "Browse").click(); return await s`);
        v.push(...judge(`motion ${mode}: the top bar's logo over a tab switch`, sw.logo));
        await toSettings();
        const innP = js(`const s = ${SAMPLE({ logo: WELCOME }, 1000)}; document.querySelector("[data-show-welcome]").click(); return await s`);
        await sleep(140); await shot(`motion-welcome-mid-${mode}`);
        const inn = await innP;
        console.log(`        in: ${brief(inn.logo)}`);
        if (mode === "on") {
          const ys = [...new Set(inn.logo.filter((f) => f[1] != null).map((f) => f[3]))];
          if (ys.length < 3) v.push(`motion on: the welcome's logo didn't rise in with its head (${J(ys.slice(0, 6))})`);
        } else v.push(...judge(`motion ${mode}: the welcome's logo coming in`, inn.logo, { appear: true }));
        await sleep(300);
        await click("[data-welcome-close]");
        return v;
      });
    }
    await reducedMotion(false);
    await setSettings({ morphs: true });

    // the fullest bar: Undo and Stop beside the rest. Last: it trashes an item of the stack's library
    await cell("logo:topbar:720:full", async () => {
      const v = [];
      const lib = (await http("GET", "/library")).json ?? [];
      const vid = lib.find((i) => !i.isScene && /\.(mp4|webm|mkv)$/i.test(i.videoPath)) ?? lib[0];
      const gone = lib.find((i) => i !== vid && i.videoPath !== vid?.videoPath);
      if (!vid || !gone) return ["the stack's library has fewer than two items — proved nothing"];
      // the undo depth is read on load; Stop follows the backend's wallpaper-changed, so the apply comes with the page open
      await http("POST", "/library/trash", { items: [gone] });
      await resize(720, 800);
      await load();
      await http("POST", "/apply", { path: vid.videoPath });
      if (!(await waitFor(async () => (await isDrawn(".topbar [aria-label=Stop]")) && (await isDrawn(".topbar [aria-label=Undo]")), 8000, 200)))
        return ["Undo and Stop never showed in the top bar — proved nothing"];
      const all = await narrowBar("720 px Undo + Stop", v, [".topbar [aria-label=Stop]", ".topbar [aria-label=Undo]"]);
      if (!all.some((r) => r.rows > 1)) v.push("the bar never wrapped — proved nothing");
      return v;
    });
  } catch (e) {
    console.log(`FAIL  probe: ${e.stack}`);
    results.push({ name: "probe", v: [e.message] });
  }
  const failed = results.filter((r) => r.v.length);
  console.log(`LOGO ${results.length - failed.length}/${results.length} passed`);
  app.exit(failed.length ? 1 : 0);
});
