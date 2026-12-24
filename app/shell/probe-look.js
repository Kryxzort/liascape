// The look toggles, checked once for the whole app instead of a cell per element — `scripts/test-ui-matrix.sh --nightly
// --probe probe-look.js` (the matrix's hermetic stack). Nightly only (.claude/rules/testing.md § What runs when): without
// --nightly (LIASCAPE_NIGHTLY) every cell SKIPs. Theme colours are the lint's (app/ui/lint/colours.mjs, `npm run lint`).
//   glowOff:<kind>  kind = focus | selected | playing | hover. The app is put in that kind of state (focus: the sidebar's
//                   focused card, then every control Tab reaches; selected: Ctrl-selected cards, Settings' "on" controls, the
//                   Workshop's filter column with a tag included; playing: the playing card and playlist-bar item; hover: one of
//                   each kind of control on the Library, Settings and Browse, up to 60 a page, each hovered for real). With glows on the state's
//                   elements must glow (else "proved nothing"); under :root.no-glow nothing on the page may glow (a coloured,
//                   blurred box-shadow or drop-shadow on any element or its ::before / ::after: black depth shadows and the
//                   spread-only rings are no glow), and each state must still show without it (the element differs from the
//                   same kind at rest: its outline, ring, fill, colour, lift).
//   motionOff:hover with motion off ("Smooth window animations" off, then prefers-reduced-motion), every kind of control on the
//                   Library (its sidebar open), Settings and Browse (the Workshop, its sidebar open) hovered with a pointer that
//                   crosses it in steps, and every button pressed and slid off (no click): the nightly judge sees nothing move
//                   (no one-shot, no hold, no tilt, no squeeze, no magnet lean, no loop). With motion on the same sweep starts
//                   animations, or it proved nothing
//   judge:planted   the nightly motion-off judge (app/shell/motion-off-judge.js, loaded by --nightly) catches a sliding element
//                   with motion off, whichever way it slides (a CSS transition, a CSS animation, element.animate(), a script
//                   writing its transform frame by frame, a loop of anything, a picture zooming, a loop left running when
//                   motion went off, a transition or an animation on an ::after, a turn or a size jumping after a delay), and lets a
//                   fade, a recolour, a slide at opacity 0, a clip put off for a fade (as a card's after its glow) and anything
//                   with motion on through
// Screenshots: <LIASCAPE_OUT>/look-<kind>-{glow,noglow}.png. Exit 1 on any FAIL. LIASCAPE_ONLY = a regex over the cell names.
const { app, BrowserWindow } = require("electron");
const { cellGate } = require("./thermal-gate"); // each cell waits while the system SSD is hot (test-ui-matrix.sh). Guard: scripts/test-lock-thermal.sh
const fs = require("fs");
const path = require("path");

const E = process.env;
const U = E.LIASCAPE_URL;
const { withToken, authHeaders } = require("./api-auth"); // the backend's API token (.claude/rules/backend/api.md § Security)
const K = JSON.parse(E.LIASCAPE_CLIPS);
const OUT = E.LIASCAPE_OUT;
const ONLY = require("./cell-filter")(E); // --only, and on a parallel stack its share of the cells (cell-filter.js)
const BS = require("./browse-source"); // only(name): show one Browse source through its Sources row
const WS_NAME = "Wallpaper Engine (Workshop)"; // the Workshop source (SteamWorkshopService.Name)
const NIGHTLY = E.LIASCAPE_NIGHTLY === "1";
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const J = JSON.stringify;
app.setPath("userData", path.join(OUT, "electron-user-data"));

async function http(method, p, body) {
  const r = await fetch(U + p, { method, headers: authHeaders({ "Content-Type": "application/json" }), body: body === undefined ? undefined : J(body) });
  let json = null; try { json = await r.json(); } catch { /* empty */ }
  return { status: r.status, json };
}
const post = (p, b = {}) => http("POST", p, b);
async function setSettings(patch) { const s0 = (await http("GET", "/settings")).json; await wrote("/settings", { ...s0, ...patch }); }
// a write the backend refused leaves the cells reading stale state
async function wrote(p, b) { const r = await post(p, b); if (!(r.status >= 200 && r.status < 300)) throw new Error(`${p} answered ${r.status}`); }

let win;
const js = (code) => win.webContents.executeJavaScript(code);
const send = (e) => win.webContents.sendInputEvent(e);
// in-page helpers. glows(roots, whole): every glow drawn by the roots (each with its ::before / ::after and, `whole`, its
// subtree): a box-shadow or drop-shadow layer with a blur, visible, in a colour that isn't black — black is depth (the
// no-glow block keeps those), a layer with no blur is a ring (state, not glow)
const PAGE = String.raw`window.__look = {
  sleep: (ms) => new Promise((r) => setTimeout(r, ms)),
  byText(sel, t) { return [...document.querySelectorAll(sel)].find((e) => e.textContent.trim() === t && e.checkVisibility()); },
  shown(e) { return !!e && e.checkVisibility({ opacityProperty: true, visibilityProperty: true }) && !e.closest("[data-leaving]"); },
  desc(e) { const c = [...e.classList].slice(0, 3).map((x) => "." + x).join(""); const l = e.getAttribute("aria-label") || e.getAttribute("data-title") || (e.children.length ? "" : e.textContent.trim().slice(0, 24));
    return e.tagName.toLowerCase() + (e.type && e.tagName === "INPUT" ? "[type=" + e.type + "]" : "") + c + (l ? "[" + l + "]" : ""); },
  layers(v) {
    if (!v || v === "none") return [];
    const out = [];
    if (v.includes("drop-shadow(")) for (const m of v.matchAll(/drop-shadow\(((?:[^()]|\((?:[^()]|\([^()]*\))*\))*)\)/g)) out.push(m[1]);
    else { let d = 0, cur = ""; for (const ch of v) { if (ch === "(") d++; if (ch === ")") d--; if (ch === "," && d === 0) { out.push(cur); cur = ""; } else cur += ch; } out.push(cur); }
    return out.map((x) => x.trim());
  },
  // a layer: "<colour> <x> <y> <blur> [<spread>] [inset]" as Chromium computes it
  glowy(layer) {
    const col = (layer.match(/^(rgba?\([^)]*\)|color\([^)]*\)|oklab\([^)]*\)|oklch\([^)]*\)|lab\([^)]*\)|lch\([^)]*\)|[a-z]+)/) || [""])[0];
    const nums = [...layer.slice(col.length).matchAll(/(-?[\d.]+)px/g)].map((m) => +m[1]);
    if (!((nums[2] || 0) > 0)) return false;
    const ch = (col.match(/-?[\d.]+/g) || []).map(Number);
    const slash = col.includes("/") ? ch[ch.length - 1] : null;
    if (col.startsWith("rgb")) return (ch.length > 3 ? ch[3] : 1) > 0.02 && ch.slice(0, 3).some((n) => n >= 40);
    if (col.startsWith("color(")) return (slash ?? 1) > 0.02 && ch.slice(0, 3).some((n) => n >= 0.16);
    if (/^(ok)?l(ab|ch)\(/.test(col)) return (slash ?? 1) > 0.02 && ch[0] >= (col.startsWith("ok") ? 0.2 : 20);
    return col !== "transparent" && col !== "black";
  },
  glows(roots, whole = true) {
    const out = [], els = new Set();
    for (const r of roots) { if (!r) continue; els.add(r); if (whole) for (const d of r.querySelectorAll("*")) els.add(d); }
    for (const e of els) {
      if (!this.shown(e)) continue;
      for (const ps of [null, "::before", "::after"]) {
        const cs = getComputedStyle(e, ps);
        if (ps && (cs.content === "none" || cs.display === "none" || +cs.opacity < 0.02 || cs.visibility === "hidden")) continue;
        for (const p of ["boxShadow", "filter"]) { const hit = this.layers(cs[p]).find((l) => this.glowy(l)); if (hit) out.push(this.desc(e) + (ps ?? "") + " " + p + ": " + hit); }
      }
    }
    return out;
  },
  // what a state shows besides a glow: the element's own look and its pseudos' and children's, minus the glow layers
  sig(e) {
    if (!e) return null;
    const strip = (v) => this.layers(v).filter((l) => !this.glowy(l)).join(", ");
    const one = (x, ps) => { const c = getComputedStyle(x, ps); return [c.display === "none" ? "x" : "", c.opacity, c.backgroundColor, c.backgroundImage.slice(0, 60), c.borderColor, c.color,
      c.outlineStyle + c.outlineColor + c.outlineWidth, strip(c.boxShadow), strip(c.filter), c.transform, c.translate, c.scale, c.textDecorationLine].join("|"); };
    return [one(e, null), one(e, "::before"), one(e, "::after"), ...[...e.querySelectorAll("*")].slice(0, 30).map((x) => one(x, null))].join("\n");
  },
  // the elements' look at rest under no-glow, kept on them: what a state is compared with (the same element, before it)
  async rest(els) { this.noGlow(true); await this.sleep(450); for (const e of els) e.__restSig = this.sig(e); this.noGlow(false); await this.sleep(450); },
  noGlow(on) { document.documentElement.classList.toggle("no-glow", on); },
}; true`;
const page = (code) => js(`(async () => { const m = window.__look; ${code} })()`);
async function loadUi() {
  await win.loadURL(withToken(U + "/"));
  for (let i = 0; i < 100; i++) { if (await js(`document.querySelectorAll('.tab').length`) >= 3) break; await sleep(100); }
  await js(PAGE); await sleep(500);
}
async function tab(name) { await page(`m.byText(".tab", ${J(name)})?.click();`); await sleep(700); }
async function shot(name) { const img = await win.webContents.capturePage(); fs.writeFileSync(path.join(OUT, `look-${name}.png`), img.toPNG()); }
const away = async () => { send({ type: "mouseMove", x: 700, y: 3 }); await sleep(80); };
async function center(expr) {
  return page(`const e = ${expr}; if (!e) return null; e.scrollIntoView({ block: "nearest" }); const b = e.getBoundingClientRect();
    const x = Math.round(b.x + b.width / 2), y = Math.round(b.y + b.height / 2); const hit = document.elementFromPoint(x, y);
    return hit && (e === hit || e.contains(hit)) ? { x, y } : null;`);
}
async function click(expr, mods = [], button = "left") {
  const c = await center(expr); if (!c) return false;
  send({ type: "mouseMove", x: c.x, y: c.y }); await sleep(40);
  send({ type: "mouseDown", x: c.x, y: c.y, button, clickCount: 1, modifiers: mods }); await sleep(40);
  send({ type: "mouseUp", x: c.x, y: c.y, button, clickCount: 1, modifiers: mods }); await sleep(250);
  return true;
}
const key = async (keyCode, mods = []) => { send({ type: "keyDown", keyCode, modifiers: mods }); send({ type: "keyUp", keyCode, modifiers: mods }); await sleep(120); };
async function reducedMotion(on) {
  const d = win.webContents.debugger;
  if (!d.isAttached()) d.attach("1.3");
  await d.sendCommand("Emulation.setEmulatedMedia", { features: [{ name: "prefers-reduced-motion", value: on ? "reduce" : "" }] });
}
const SETTLE = 450; // the longest glow / ring transition (index.css: box-shadow .25s, the sidebar tiles' .3s) and a frame

// Under no-glow: does hovering the element change a pixel of it? At rest the pointer is just left of it, so a hover of what
// holds it (a Settings row's fill) isn't the element's own; read once its one-shots have ended.
async function hoverShows(el, c) {
  const b = await page(`m.noGlow(true); const b = ${el}.getBoundingClientRect(); return { x: Math.ceil(b.x), y: Math.ceil(b.y), width: Math.floor(b.width), height: Math.floor(b.height) };`);
  const snap = async (x) => { send({ type: "mouseMove", x: x - 2, y: c.y }); await sleep(40); send({ type: "mouseMove", x, y: c.y }); await sleep(1300); return (await win.webContents.capturePage(b)).toBitmap(); };
  const rest = await snap(Math.max(2, b.x - 7)), hov = await snap(c.x);
  await page(`m.noGlow(false);`);
  if (!rest.length || rest.length !== hov.length) throw new Error("no pixels to compare a hover by");
  let n = 0;
  for (let i = 0; i + 3 < rest.length; i += 4) if ([0, 1, 2].some((k) => Math.abs(rest[i + k] - hov[i + k]) > 10)) n++;
  return n >= 12;
}

// One state, judged: `state` is an expression for its elements (an array); with glows on they glow, under no-glow nothing on
// the page does and each still differs from its own look at rest (`rest` "before": takeRest(…) kept it on the element before
// the state; an expression: an element of the same kind at rest, where the state can't be taken off; null: not judged here).
const takeRest = (els) => page(`await m.rest(${els}); return null;`);
async function judgeState(v, what, state, rest, { whole = true, glows = true } = {}) {
  const r = await page(`const st = (${state}).filter((e) => m.shown(e)); if (!st.length) return { none: true };
    m.noGlow(false); await m.sleep(${SETTLE}); const on = m.glows(st, ${whole});
    m.noGlow(true); await m.sleep(${SETTLE}); const off = m.glows([document.body]);
    const before = ${J(rest === "before")}; const rs = ${rest && rest !== "before" ? rest : "null"};
    const shows = before ? st.map((e) => (e.__restSig == null ? null : m.sig(e) !== e.__restSig)) : rs ? st.map((e) => m.sig(e) !== m.sig(rs)) : ${rest ? "[null]" : "null"};
    m.noGlow(false); await m.sleep(${SETTLE});
    return { n: st.length, on, off, shows, names: st.slice(0, 6).map((e) => m.desc(e)) };`);
  if (r.none) { v.push(`${what}: nothing in that state on the page — proved nothing`); return null; }
  console.log(`        ${what}: ${r.n} (${r.names.join(", ")}); glowing with glows on: ${r.on.length}; under no-glow: ${r.off.length}`);
  if (glows && !r.on.length) v.push(`${what}: no glow with glows on either — proved nothing (${r.names.join(", ")})`);
  for (const g of r.off) v.push(`${what}, no-glow: still glows — ${g}`);
  if (r.shows) r.shows.forEach((s, i) => { if (s == null) v.push(`${what}: no look at rest to compare ${r.names[i] ?? "an element"} with — proved nothing`); else if (!s) v.push(`${what}, no-glow: ${r.names[i] ?? "an element"} looks the same as one at rest — the state shows only as a glow`); });
  return r;
}

app.whenReady().then(async () => {
  win = new BrowserWindow({ show: true, useContentSize: true, width: 1400, height: 900, webPreferences: { backgroundThrottling: false } });
  win.focus();
  const results = [];
  const { listing } = require("./cell-list");
  const cell = async (name, fn) => {
    if (listing(name)) return;
    if (ONLY && !ONLY.test(name)) return;
    if (!NIGHTLY) { console.log(`SKIP  ${name} — nightly only (scripts/test-ui-matrix.sh --nightly)`); return; }
    await cellGate();
    let v;
    try { v = await fn(); } catch (e) { v = [`ERROR ${e.message}`]; }
    results.push({ name, v });
    console.log(`${v.length ? "FAIL" : "PASS"}  ${name}`);
    for (const x of v) console.log(`        - ${x}`);
    await away();
  };
  try {
    await wrote("/playlist/state", { videoPaths: K, settings: null, name: null });
    await setSettings({ glows: true, morphs: true, liveWallpaperBehindAllTabs: false, isPlaylistBarCollapsed: false, settingsLevel: "expert" });
    await loadUi();

    await cell("glowOff:focus", async () => {
      const v = [];
      await tab("Library");
      // the sidebar's focused card (a right-click focuses it and opens the sidebar)
      await away(); await takeRest(`document.querySelectorAll(".lib-scroll .card")`);
      await click(`document.querySelector(".lib-scroll .card:not(.playing)")`, [], "right"); await sleep(700); await away();
      await judgeState(v, "the sidebar's focused card", `[...document.querySelectorAll(".lib-scroll .card.focused")]`, "before");
      await shot("focus-glow"); await page(`m.noGlow(true); await m.sleep(${SETTLE});`); await shot("focus-noglow"); await page(`m.noGlow(false);`);
      await key("Escape"); await sleep(400);
      // every control Tab reaches on the Library and in Settings: what glows on focus must not under no-glow, and keeps its ring
      let lit = 0, seen = 0;
      for (const t of ["Library", "Settings"]) {
        await tab(t); await page(`document.activeElement?.blur(); window.scrollTo(0, 0);`);
        for (let i = 0; i < 30; i++) {
          await key("Tab"); await sleep(SETTLE);
          const r = await page(`const e = document.activeElement; if (!e || e === document.body) return null;
            const on = m.glows([e], false); m.noGlow(true); await m.sleep(${SETTLE}); const off = m.glows([e], false);
            const ring = getComputedStyle(e).outlineStyle !== "none" || m.layers(getComputedStyle(e).boxShadow).length > 0; m.noGlow(false);
            return { el: m.desc(e), on: on.length, off, ring, kbd: document.documentElement.classList.contains("kbd-nav") };`);
          if (!r) continue;
          seen++; if (r.on) lit++;
          for (const g of r.off) v.push(`${t}: focused ${r.el}, no-glow: still glows — ${g}`);
          if (r.on && !r.ring) v.push(`${t}: focused ${r.el}, no-glow: no focus ring left (it showed only as a glow)`);
          if (!r.kbd) v.push(`${t}: Tab didn't set kbd-nav — the focus rings can't show`);
        }
      }
      console.log(`        Tab: ${seen} controls focused, ${lit} glowing on focus`);
      if (!seen) v.push("Tab focused nothing — proved nothing");
      else if (!lit) v.push(`nothing Tab reached glowed with glows on (${seen} focused) — proved nothing`);
      return v;
    });

    await cell("glowOff:selected", async () => {
      const v = [];
      await tab("Library"); await page(`window.scrollTo(0, 0);`);
      await away(); await takeRest(`document.querySelectorAll(".lib-scroll .card")`);
      await click(`document.querySelectorAll(".lib-scroll .card:not(.playing)")[0]`, ["control"]);
      await click(`document.querySelectorAll(".lib-scroll .card:not(.playing)")[1]`, ["control"]); await away();
      await judgeState(v, "Ctrl-selected cards", `[...document.querySelectorAll(".lib-scroll .card.selected")]`, "before");
      await shot("selected-glow"); await page(`m.noGlow(true); await m.sleep(${SETTLE});`); await shot("selected-noglow"); await page(`m.noGlow(false);`);
      await key("Escape"); await sleep(300);
      // Settings: the chosen tab's pill, the level picker's highlight, every "on" control
      await tab("Settings");
      await judgeState(v, "Settings' on-states", `[...document.querySelectorAll(".tab-pill, .seg-hl, .settings input:checked, .settings .on, .settings [aria-checked=true], .settings [aria-pressed=true]")]`, null, { whole: false });
      // (the glows are judged above; here that a ticked box shows at all; a chosen option's fill is its .seg-hl)
      await judgeState(v, "Settings' ticked boxes", `[...document.querySelectorAll(".settings input[type=checkbox]:checked")]`, `document.querySelector(".settings input[type=checkbox]:not(:checked)")`, { whole: false, glows: false });
      // Browse → the Workshop (the stack's fixture lists it), the filter column open, a tag included: the lit toggle, the segment
      await tab("Browse");
      await page(`await ${BS.only(JSON.stringify(WS_NAME))}; await m.sleep(900);
        const t = document.querySelector("[data-sortsplit] [data-wf-toggle]"); if (t?.getAttribute("aria-expanded") === "true") { t.click(); await m.sleep(800); }
        if (t) await m.rest([t]); if (t && t.getAttribute("aria-expanded") !== "true") { t.click(); await m.sleep(800); }
        const s = [...document.querySelectorAll(".wf-col .wf-row [data-seg=inc]")].find((e) => m.shown(e)); if (s) await m.rest([s]); s?.click(); await m.sleep(500);`);
      // each on its own: one glowing among the column's dozens of chosen segments proves nothing about these two
      await judgeState(v, "the Workshop's included tag", `[...document.querySelectorAll(".wf-col .wf-row [data-seg=inc][aria-checked=true]")]`, "before", { whole: false });
      await judgeState(v, "the lit filter toggle", `[...document.querySelectorAll("[data-sortsplit] [data-wf-toggle]")]`, "before", { whole: false });
      // put the Workshop back as it was (the filter is kept: a tag left on lists nothing later cells can open)
      await page(`for (const s of document.querySelectorAll(".wf-col .wf-row [data-seg=inc][aria-checked=true]")) s.closest(".wf-row")?.querySelector("[data-seg=off]")?.click();
        await m.sleep(300); const t = document.querySelector("[data-sortsplit] [data-wf-toggle]"); if (t?.getAttribute("aria-expanded") === "true") t.click(); await m.sleep(500);`);
      if (await page(`return document.querySelectorAll(".wf-col .wf-seg[aria-checked=true]:not([data-seg=off])").length;`)) v.push("set-up: the included tag didn't clear");
      return v;
    });

    await cell("glowOff:playing", async () => {
      const v = [];
      await loadUi(); await tab("Library"); await away();
      await takeRest(`document.querySelectorAll(".lib-scroll .card:not(.playing), .pl-item:not(.playing)")`);
      await wrote("/apply", { path: K[0] });
      for (let i = 0; i < 60 && (await http("GET", "/current")).json?.path !== K[0]; i++) await sleep(250);
      for (let i = 0; i < 40 && !(await page(`return !!document.querySelector(".lib-scroll .card.playing") && !!document.querySelector(".pl-item.playing");`)); i++) await sleep(250);
      await away(); await sleep(SETTLE);
      await judgeState(v, "the playing card", `[...document.querySelectorAll(".lib-scroll .card.playing")]`, "before");
      await judgeState(v, "the playing playlist-bar item", `[...document.querySelectorAll(".pl-item.playing")]`, "before");
      await shot("playing-glow"); await page(`m.noGlow(true); await m.sleep(${SETTLE});`); await shot("playing-noglow"); await page(`m.noGlow(false);`);
      return v;
    });

    await cell("glowOff:hover", async () => {
      const v = [];
      let lit = 0, tried = 0; const names = [];
      for (const t of ["Library", "Settings", "Browse"]) {
        await tab(t); await page(`window.scrollTo(0, 0);`); await away(); await sleep(SETTLE);
        // what reacts to a pointer, one of each kind, up to 60 a page
        const n = await page(`const all = [...document.querySelectorAll("button, [role=button], .card, .pl-item, .srow, .side-tile, .side-sec, .ssection, input[type=checkbox], input[type=range], .seg-opt, a[href]")]
          .filter((e) => m.shown(e) && !e.disabled && !e.closest(".topbar .tabs") && (() => { const b = e.getBoundingClientRect(); return b.width > 4 && b.height > 4 && b.bottom > 0 && b.top < innerHeight && b.right > 0 && b.left < innerWidth; })());
          // one of each kind (an "on" / "active" one is a kind of its own: the state decides what a hover shows), in page order
          const seen = new Set(); window.__hov = [];
          for (const e of all) { const k = e.tagName + "." + [...e.classList].filter((c) => !/^(focused|selected|playing|hov|open|closing|lit)$/.test(c)).sort().join(".") + "|" + (e.querySelector("svg.lucide")?.getAttribute("class") ?? "");
            if (seen.has(k) || window.__hov.length >= 60) continue; seen.add(k); window.__hov.push(e); } return window.__hov.length;`);
        for (let i = 0; i < n; i++) {
          const el = `window.__hov[${i}]`;
          const rest = await page(`m.noGlow(true); await m.sleep(60); const s = m.sig(${el}); m.noGlow(false); return s;`);
          const c = await center(el); if (!c) continue;
          send({ type: "mouseMove", x: c.x - 2, y: c.y }); await sleep(40); send({ type: "mouseMove", x: c.x, y: c.y }); await sleep(SETTLE);
          const r = await page(`const e = ${el}; if (!e.matches(":hover")) return null; const hov = [...document.querySelectorAll(".pl-hover-glow")];
            const on = m.glows([e, ...hov]); m.noGlow(true); await m.sleep(${SETTLE});
            const off = m.glows([document.body]); const sig = m.sig(e); m.noGlow(false);
            return { el: m.desc(e), on: on.length, off: [...new Set(off)], sig };`);
          await away(); await sleep(150);
          if (!r) continue;
          tried++; if (r.on) lit++;
          names.push(`${t}: ${r.el} glows=${r.on} same=${r.sig === rest}`);
          for (const g of r.off) v.push(`${t}: hovered ${r.el}, no-glow: still glows — ${g}`);
          // the same computed style: the pixels decide (a slider's thumb and a native control's own shading are in no style)
          if (r.on && rest != null && r.sig === rest && !(await hoverShows(el, c))) v.push(`${t}: hovered ${r.el}, no-glow: looks the same as at rest — its hover shows only as a glow`);
        }
      }
      fs.writeFileSync(path.join(OUT, "look-hovered.txt"), names.join("\n") + "\n");
      console.log(`        ${tried} controls hovered, ${lit} glowing on hover (look-hovered.txt)`);
      if (!lit) v.push(`nothing glowed on hover with glows on (${tried} hovered) — proved nothing`);
      return v;
    });

    // one of every kind of control, hovered with a pointer crossing it in steps (a magnet would lean, a one-shot play, a hold
    // turn), then each button pressed and slid off before the release (the squeeze, and no click); `seen` = what the judge
    // noted meanwhile (with motion off), `ran` = the animations running a moment after each (with motion on)
    const sweep = async (pages, off) => {
      const out = { hovered: [], seen: [], ran: {}, blind: [], shut: [] };
      for (const pg of pages) {
        await loadUi(); await tab(pg.tab); await away(); if (pg.pre) await page(pg.pre);
        if (pg.side) {
          for (let i = 0; i < 100 && !(await page(`return m.shown(${pg.side});`)); i++) await sleep(100); // the list isn't in yet
          await sleep(300); await click(pg.side, [], "right"); await sleep(700);
          if (!(await page(`return m.shown(document.querySelector(".side-panel:not(.closing)"));`))) out.shut.push(pg.tab);
        }
        await sleep(300); await away();
        const n = await page(`const kind = (e) => e.tagName + "." + [...e.classList].filter((c) => !/^(on|active|hov|focused|selected|playing|open|lit)$/.test(c)).sort().join(".")
            + "|" + (e.querySelector("svg.lucide")?.getAttribute("class") ?? "") + "|" + (e.getAttribute("aria-label") ?? "");
          const seen = new Set(); window.__sw = [];
          for (const e of document.querySelectorAll("button, [role=button], .card, .pl-item, .srow, .side-tile, .side-sec, .ssection, .seg-opt, a[href]")) {
            if (!m.shown(e) || e.disabled || window.__sw.length >= 60) continue;
            const b = e.getBoundingClientRect(); if (b.width < 6 || b.height < 6 || b.bottom < 0 || b.top > innerHeight || b.right < 0 || b.left > innerWidth) continue;
            const k = kind(e); if (seen.has(k)) continue; seen.add(k); window.__sw.push(e); }
          window.__motionOffSeen && (window.__motionOffSeen.length = 0); return window.__sw.length;`);
        // what ran because of this control: an animation on it, in it or on what holds it (a card's lift)
        const ran = async (el) => { out.ran[pg.tab] = (out.ran[pg.tab] ?? 0) + (await page(`const e = ${el}; return document.getAnimations().filter((a) => { const t = a.effect?.target; return a.playState === "running" && t && (e.contains(t) || t.contains(e)); }).length;`)); };
        if (off && !(await page(`return document.documentElement.classList.contains("no-motion") && !!window.__motionOffSeen;`))) { out.blind.push(pg.tab); continue; }
        for (let i = 0; i < n; i++) {
          const el = `window.__sw[${i}]`;
          const g = await page(`const e = ${el}; e.scrollIntoView({ block: "nearest" }); const b = e.getBoundingClientRect(); const y = Math.round(b.y + b.height / 2);
            const xs = [0.2, 0.4, 0.6, 0.8].map((f) => Math.round(b.x + b.width * f)); const hit = document.elementFromPoint(xs[1], y);
            return hit && (e === hit || e.contains(hit)) ? { xs, y, name: m.desc(e), press: e.matches("button") && !e.closest(".pl-item, .card, [draggable=true], .ord-item, .seg") } : null;`);
          if (!g) continue;
          out.hovered.push(pg.tab + ": " + g.name);
          for (const x of g.xs) { send({ type: "mouseMove", x, y: g.y }); await sleep(30); }
          await sleep(350);
          if (g.press) {
            const x = g.xs[1];
            send({ type: "mouseDown", x, y: g.y, button: "left", clickCount: 1 }); await sleep(150);
            await ran(el);
            send({ type: "mouseMove", x: 700, y: 3, modifiers: ["leftButtonDown"] }); await sleep(40);
            send({ type: "mouseUp", x: 700, y: 3, button: "left", clickCount: 1 }); await sleep(150);
          } else await ran(el);
          await away(); await sleep(100);
        }
        out.seen.push(...(await page(`return (window.__motionOffSeen ?? []).map((x) => ${J(pg.tab)} + ": " + x.el + " — " + x.kind + " " + (x.prop ?? x.name ?? (x.props ?? []).join(",")));`)));
      }
      return out;
    };
    await cell("motionOff:hover", async () => {
      const v = [];
      const PAGES = [{ tab: "Library", side: `document.querySelector(".lib-scroll .card")` }, { tab: "Settings" },
        // the Workshop (the stack's fixture lists five), not the first source: a web source lists nothing here
        { tab: "Browse", pre: `await ${BS.only(JSON.stringify(WS_NAME))};
            for (let i = 0; i < 50 && !document.querySelector(".scroll:not(.lib-scroll) .card:not(.skel-card)"); i++) await m.sleep(100); await m.sleep(400);`,
          side: `document.querySelector(".scroll:not(.lib-scroll) .card:not(.skel-card)")` }];
      try {
        const on = await sweep(PAGES, false);
        console.log(`        motion on: ${on.hovered.length} controls swept, animations running on them: ${J(on.ran)}`);
        for (const p of on.shut) v.push(`motion on, ${p}: its sidebar didn't open — proved nothing there`);
        for (const p of PAGES) if (!on.ran[p.tab]) v.push(`motion on, ${p.tab}: the sweep started no animation on a control either — proved nothing`);
        for (const mode of ["off", "reduced"]) {
          if (mode === "off") await setSettings({ morphs: false }); else { await setSettings({ morphs: true }); await reducedMotion(true); }
          await loadUi();
          if (!(await page(`return document.documentElement.classList.contains("no-motion");`))) { v.push(`motion ${mode}: no :root.no-motion — proved nothing`); continue; }
          const r = await sweep(PAGES, true);
          for (const p of r.shut) v.push(`motion ${mode}, ${p}: its sidebar didn't open — proved nothing there`);
          for (const p of r.blind) v.push(`motion ${mode}, ${p}: no :root.no-motion or no judge on the page — proved nothing`);
          fs.writeFileSync(path.join(OUT, `look-swept-${mode}.txt`), r.hovered.join("\n") + "\n");
          console.log(`        motion ${mode}: ${r.hovered.length} controls swept (look-swept-${mode}.txt); the judge saw ${r.seen.length}`);
          if (r.hovered.length < 20) v.push(`motion ${mode}: only ${r.hovered.length} controls swept — proved nothing`);
          for (const x of [...new Set(r.seen)]) v.push(`motion ${mode}: moved — ${x}`);
        }
      } finally { await setSettings({ morphs: true }); await reducedMotion(false); await loadUi(); }
      if (!(await page(`return !!window.__motionOffWatch;`))) v.push("no motion-off judge in the page (app/shell/motion-off-judge.js: run with --nightly) — proved nothing");
      return v;
    });

    // the nightly judge itself: each way of sliding, planted with motion off, is caught; a fade, a recolour and a slide with
    // motion on are not
    await cell("judge:planted", async () => {
      const v = [];
      const r = await page(`if (!window.__motionOffWatch) return null; window.__motionOffPlanted.length = 0;
        const root = document.documentElement, had = root.classList.contains("no-motion");
        const mk = (css) => { const d = document.createElement("div"); d.dataset.motionOffPlanted = "1"; d.style.cssText = "position:fixed;left:10px;top:10px;width:40px;height:40px;background:var(--accent);" + css; document.body.append(d); return d; };
        const st = document.createElement("style"); st.textContent = "@keyframes mo-planted { from { transform: translateX(0) } to { transform: translateX(80px) } } .mo-pseudo::after { content: ''; position: absolute; left: 0; top: 0; width: 10px; height: 10px; background: var(--danger); transition: transform .3s linear } .mo-pseudo.go::after { transform: translateX(60px) } .mo-pseudo-hid::after { content: ''; position: absolute; left: 0; top: 0; width: 10px; height: 10px; background: var(--danger); transition: translate .3s linear } .mo-pseudo-hid.go::after { translate: 60px } .mo-pseudo-anim::after { content: ''; position: absolute; left: 0; top: 0; width: 10px; height: 10px; background: var(--danger); animation: mo-planted .3s linear }"; document.head.append(st);
        const run = async () => {
          const a = mk("transition: transform .3s linear"); await m.sleep(50); a.style.transform = "translateX(80px)";
          const b = mk(""); await m.sleep(20); b.style.animation = "mo-planted .3s linear";
          const c = mk(""); c.animate([{ transform: "translateY(0)" }, { transform: "translateY(60px)" }], { duration: 300 });
          const d = mk(""); for (let i = 1; i <= 6; i++) { d.style.transform = "translateX(" + i * 10 + "px)"; await new Promise((r) => requestAnimationFrame(r)); }
          const g = mk(""); g.animate([{ opacity: 1 }, { opacity: 0.4 }], { duration: 300, iterations: Infinity });
          const im = mk(""), pic = document.createElement("img"); pic.src = "data:,"; pic.style.cssText = "width:40px;height:40px;transition:scale .3s linear"; im.append(pic); await m.sleep(50); pic.style.scale = "1.5";
          const hid = mk("opacity:0; transition: translate .3s linear"); await m.sleep(50); hid.style.translate = "80px";
          const f = mk("transition: opacity .3s linear, background-color .3s linear"); await m.sleep(50); f.style.opacity = "0.3"; f.style.backgroundColor = "var(--danger)";
          const pt = mk(""); pt.className = "mo-pseudo"; await m.sleep(50); pt.classList.add("go");
          const ph = mk("opacity:0"); ph.className = "mo-pseudo-hid"; await m.sleep(50); ph.classList.add("go");
          const pa = mk(""); await m.sleep(20); pa.className = "mo-pseudo-anim";
          // zero-length transitions behind a delay: a clip let go or taken back (a card's, after its glow) and a jump
          const fl = mk("overflow:hidden; content-visibility:auto; transition: overflow 0s .1s allow-discrete, content-visibility 0s .1s allow-discrete"), jp = mk("transition: rotate 0s .1s, height 0s .1s");
          await m.sleep(50); fl.style.overflow = "visible"; fl.style.contentVisibility = "visible"; jp.style.rotate = "45deg"; jp.style.height = "80px";
          await m.sleep(400); for (const x of [a, b, c, d, f, g, im, hid, pt, ph, pa, fl, jp]) x.remove(); };
        // a loop already running when motion goes off
        const early = mk(""); early.animate([{ transform: "rotate(0deg)" }, { transform: "rotate(90deg)" }], { duration: 300, iterations: Infinity });
        root.classList.remove("no-motion"); await m.sleep(50); await run(); const on = window.__motionOffPlanted.splice(0);
        root.classList.add("no-motion"); await m.sleep(900); const kept = window.__motionOffPlanted.splice(0); early.remove();
        await run(); const off = window.__motionOffPlanted.splice(0);
        root.classList.toggle("no-motion", had); st.remove();
        return { on, off, kept };`);
      if (!r) return ["no motion-off judge in the page (app/shell/motion-off-judge.js: run with --nightly) — proved nothing"];
      console.log(`        motion on: ${r.on.length} noted; motion off: ${J(r.off.map((x) => x.kind + " " + (x.prop ?? x.name ?? (x.props ?? []).join(","))))}`);
      if (r.on.length) v.push(`motion on: the judge noted ${J(r.on)} — it judges only with motion off`);
      for (const k of ["transition", "animation", "script animation", "script motion", "loop"]) if (!r.off.some((x) => x.kind === k)) v.push(`motion off: a slide by ${k} wasn't caught`);
      if (!r.off.some((x) => x.kind === "transition" && x.prop === "scale")) v.push("motion off: a picture zoomed by a transition wasn't caught");
      if (!r.off.some((x) => x.kind === "transition" && x.prop === "transform" && x.pseudo === "::after")) v.push("motion off: a slide of an ::after by a transition wasn't caught");
      if (!r.off.some((x) => x.kind === "animation" && x.pseudo === "::after")) v.push("motion off: a slide of an ::after by an animation wasn't caught");
      if (!r.kept.some((x) => x.kind === "loop")) v.push("motion off: a loop already running when motion went off wasn't caught");
      if (r.off.some((x) => x.prop === "translate")) v.push("motion off: an element at opacity 0 was taken for motion (no one sees it move)");
      for (const p of ["rotate", "height"]) if (!r.off.some((x) => x.kind === "transition" && x.prop === p)) v.push(`motion off: a ${p} jumping after a delay (a zero-length transition) wasn't caught`);
      const flips = r.off.filter((x) => /overflow|content-visibility/.test(x.prop ?? ""));
      if (flips.length) v.push(`motion off: a clip put off for a fade was taken for motion: ${J(flips)}`);
      const still = r.off.filter((x) => /opacity|background-color/.test(x.prop ?? ""));
      if (still.length) v.push(`motion off: a fade or a recolour was taken for motion: ${J(still)}`);
      return v;
    });
  } catch (e) {
    results.push({ name: "setup", v: [e.message] });
    console.log(`ERROR setup: ${e.message}`);
  }
  const fail = results.filter((r) => r.v.length).length;
  console.log(`LOOK pass=${results.length - fail} fail=${fail}${NIGHTLY ? "" : " (nightly only: every cell skipped)"}`);
  app.exit(fail ? 1 : 0);
});
