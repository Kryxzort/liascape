// The look toggles, checked once for the whole app instead of a cell per element — `scripts/test-ui-matrix.sh --nightly
// --probe probe-look.js` (the matrix's hermetic stack). Nightly only (.claude/rules/testing.md § What runs when): without
// --nightly (LIASCAPE_NIGHTLY) every cell SKIPs. Theme colours are the lint's (app/ui/lint/colours.mjs, `npm run lint`).
//   glowOff:<kind>  kind = focus | selected | playing | hover. The app is put in that kind of state (focus: the sidebar's
//                   focused card, then every control Tab reaches; selected: Ctrl-selected cards, Settings' "on" controls, the
//                   Workshop's filter column with a tag included; playing: the playing card and playlist-bar item; hover: up to
//                   40 controls a page on the Library, Settings and Browse, each hovered for real). With glows on the state's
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
//                   writing its transform frame by frame, a loop of anything), and lets a fade, a recolour and anything with
//                   motion on through
// Screenshots: <LIASCAPE_OUT>/look-<kind>-{glow,noglow}.png. Exit 1 on any FAIL. LIASCAPE_ONLY = a regex over the cell names.
const { app, BrowserWindow } = require("electron");
const fs = require("fs");
const path = require("path");

const E = process.env;
const U = E.LIASCAPE_URL;
const { withToken, authHeaders } = require("./api-auth"); // the backend's API token (.claude/rules/backend/api.md § Security)
const K = JSON.parse(E.LIASCAPE_CLIPS);
const OUT = E.LIASCAPE_OUT;
const ONLY = E.LIASCAPE_ONLY ? new RegExp(E.LIASCAPE_ONLY) : null;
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
async function setSettings(patch) { const s0 = (await http("GET", "/settings")).json; await post("/settings", { ...s0, ...patch }); }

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

// Under no-glow: does hovering the element change a pixel of it?
async function hoverShows(el, c) {
  const b = await page(`m.noGlow(true); const b = ${el}.getBoundingClientRect(); return { x: Math.floor(b.x) - 4, y: Math.floor(b.y) - 4, width: Math.ceil(b.width) + 8, height: Math.ceil(b.height) + 8 };`);
  const clip = { x: Math.max(0, b.x), y: Math.max(0, b.y), width: b.width, height: b.height };
  const snap = async () => (await win.webContents.capturePage(clip)).toBitmap();
  await away(); await sleep(SETTLE); const rest = await snap();
  send({ type: "mouseMove", x: c.x - 2, y: c.y }); await sleep(40); send({ type: "mouseMove", x: c.x, y: c.y }); await sleep(SETTLE); const hov = await snap();
  await page(`m.noGlow(false);`);
  let n = 0;
  for (let i = 0; i + 3 < Math.min(rest.length, hov.length); i += 4) if ([0, 1, 2].some((k) => Math.abs(rest[i + k] - hov[i + k]) > 10)) n++;
  return n >= 12;
}

// One state, judged: `state` is an expression for its elements (an array), `rest` one for an element of the same kind at rest
// (or null); with glows on they glow, under no-glow nothing on the page does and each still differs from `rest`.
async function judgeState(v, what, state, rest, { whole = true } = {}) {
  const r = await page(`const st = (${state}).filter((e) => m.shown(e)); if (!st.length) return { none: true };
    m.noGlow(false); await m.sleep(${SETTLE}); const on = m.glows(st, ${whole});
    m.noGlow(true); await m.sleep(${SETTLE}); const off = m.glows([document.body]);
    const rs = ${rest ?? "null"}; const shows = rs ? st.map((e) => m.sig(e) !== m.sig(rs)) : null;
    m.noGlow(false); await m.sleep(${SETTLE});
    return { n: st.length, on, off, shows, names: st.slice(0, 6).map((e) => m.desc(e)) };`);
  if (r.none) { v.push(`${what}: nothing in that state on the page — proved nothing`); return null; }
  console.log(`        ${what}: ${r.n} (${r.names.join(", ")}); glowing with glows on: ${r.on.length}; under no-glow: ${r.off.length}`);
  if (!r.on.length) v.push(`${what}: no glow with glows on either — proved nothing (${r.names.join(", ")})`);
  for (const g of r.off) v.push(`${what}, no-glow: still glows — ${g}`);
  if (r.shows) r.shows.forEach((s, i) => { if (!s) v.push(`${what}, no-glow: ${r.names[i] ?? "an element"} looks the same as one at rest — the state shows only as a glow`); });
  return r;
}

app.whenReady().then(async () => {
  win = new BrowserWindow({ show: true, useContentSize: true, width: 1400, height: 900, webPreferences: { backgroundThrottling: false } });
  win.focus();
  const results = [];
  const cell = async (name, fn) => {
    if (ONLY && !ONLY.test(name)) return;
    if (!NIGHTLY) { console.log(`SKIP  ${name} — nightly only (scripts/test-ui-matrix.sh --nightly)`); return; }
    let v;
    try { v = await fn(); } catch (e) { v = [`ERROR ${e.message}`]; }
    results.push({ name, v });
    console.log(`${v.length ? "FAIL" : "PASS"}  ${name}`);
    for (const x of v) console.log(`        - ${x}`);
    await away();
  };
  try {
    await post("/playlist/state", { videoPaths: K, settings: null, name: null });
    await setSettings({ glows: true, morphs: true, liveWallpaperBehindAllTabs: false, isPlaylistBarCollapsed: false, settingsLevel: "expert" });
    await loadUi();

    await cell("glowOff:focus", async () => {
      const v = [];
      await tab("Library");
      // the sidebar's focused card (a right-click focuses it and opens the sidebar)
      await click(`document.querySelector(".lib-scroll .card:not(.playing)")`, [], "right"); await sleep(700); await away();
      await judgeState(v, "the sidebar's focused card", `[...document.querySelectorAll(".lib-scroll .card.focused")]`, `document.querySelector(".lib-scroll .card:not(.focused):not(.selected):not(.playing)")`);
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
      return v;
    });

    await cell("glowOff:selected", async () => {
      const v = [];
      await tab("Library"); await page(`window.scrollTo(0, 0);`);
      await click(`document.querySelectorAll(".lib-scroll .card:not(.playing)")[0]`, ["control"]);
      await click(`document.querySelectorAll(".lib-scroll .card:not(.playing)")[1]`, ["control"]); await away();
      await judgeState(v, "Ctrl-selected cards", `[...document.querySelectorAll(".lib-scroll .card.selected")]`, `document.querySelector(".lib-scroll .card:not(.selected):not(.focused):not(.playing)")`);
      await shot("selected-glow"); await page(`m.noGlow(true); await m.sleep(${SETTLE});`); await shot("selected-noglow"); await page(`m.noGlow(false);`);
      await key("Escape"); await sleep(300);
      // Settings: the chosen tab's pill, the level picker's highlight, every "on" control
      await tab("Settings");
      await judgeState(v, "Settings' on-states", `[...document.querySelectorAll(".tab-pill, .seg-hl, .settings input:checked, .settings .on, .settings [aria-checked=true], .settings [aria-pressed=true]")]`, null, { whole: false });
      // Browse → the Workshop (the stack's fixture lists it), the filter column open, a tag included: the lit toggle, the segment
      await tab("Browse");
      await page(`const p = [...document.querySelectorAll(".pill")].find((e) => /Workshop/.test(e.textContent) && e.checkVisibility()); p?.click(); await m.sleep(900);
        const t = document.querySelector("[data-sortsplit] [data-wf-toggle]"); if (t && t.getAttribute("aria-expanded") !== "true") { t.click(); await m.sleep(800); }
        const s = [...document.querySelectorAll(".wf-col .wf-row [data-seg=inc]")].find((e) => m.shown(e)); s?.click(); await m.sleep(500);`);
      // each on its own: one glowing among the column's dozens of chosen segments proves nothing about these two
      await judgeState(v, "the Workshop's included tag", `[...document.querySelectorAll(".wf-col .wf-row [data-seg=inc][aria-checked=true]")]`, `document.querySelector(".wf-col .wf-row [data-seg=inc]:not([aria-checked=true])")`, { whole: false });
      await judgeState(v, "the lit filter toggle", `[...document.querySelectorAll("[data-sortsplit] [data-wf-toggle]")]`, null, { whole: false });
      await page(`const s = [...document.querySelectorAll(".wf-col .wf-row [data-seg=inc][aria-checked=true]")][0]; if (s) { const n = s.closest(".wf-row")?.querySelector("[data-seg=any], [data-seg=none], [data-seg=neutral]"); n?.click(); }`);
      return v;
    });

    await cell("glowOff:playing", async () => {
      const v = [];
      await post("/apply", { path: K[0] });
      for (let i = 0; i < 60 && (await http("GET", "/current")).json?.path !== K[0]; i++) await sleep(250);
      await loadUi(); await tab("Library");
      await judgeState(v, "the playing card", `[...document.querySelectorAll(".lib-scroll .card.playing")]`, `document.querySelector(".lib-scroll .card:not(.playing):not(.selected):not(.focused)")`);
      await judgeState(v, "the playing playlist-bar item", `[...document.querySelectorAll(".pl-item.playing")]`, `document.querySelector(".pl-item:not(.playing)")`);
      await shot("playing-glow"); await page(`m.noGlow(true); await m.sleep(${SETTLE});`); await shot("playing-noglow"); await page(`m.noGlow(false);`);
      return v;
    });

    await cell("glowOff:hover", async () => {
      const v = [];
      let lit = 0, tried = 0;
      for (const t of ["Library", "Settings", "Browse"]) {
        await tab(t); await page(`window.scrollTo(0, 0);`); await away(); await sleep(SETTLE);
        // up to 40 hover targets spread over the page: what reacts to a pointer
        const n = await page(`const all = [...document.querySelectorAll("button, [role=button], .card, .pill, .pl-item, .srow, .side-tile, .side-sec, .ssection, input[type=checkbox], input[type=range], .seg-opt, a[href]")]
          .filter((e) => m.shown(e) && !e.disabled && !e.closest(".topbar .tabs") && (() => { const b = e.getBoundingClientRect(); return b.width > 4 && b.height > 4 && b.bottom > 0 && b.top < innerHeight && b.right > 0 && b.left < innerWidth; })());
          const step = Math.max(1, all.length / 40); window.__hov = []; for (let i = 0; i < all.length && window.__hov.length < 40; i += step) window.__hov.push(all[Math.floor(i)]); return window.__hov.length;`);
        for (let i = 0; i < n; i++) {
          const el = `window.__hov[${i}]`;
          const rest = await page(`m.noGlow(true); await m.sleep(60); const s = m.sig(${el}); m.noGlow(false); return s;`);
          const c = await center(el); if (!c) continue;
          send({ type: "mouseMove", x: c.x - 2, y: c.y }); await sleep(40); send({ type: "mouseMove", x: c.x, y: c.y }); await sleep(SETTLE);
          const r = await page(`const e = ${el}; if (!e.matches(":hover")) return null; const hov = [...document.querySelectorAll(".pl-hover-glow")];
            const on = m.glows([e, ...hov]); m.noGlow(true); await m.sleep(${SETTLE});
            const off = m.glows([e, ...hov, ...document.querySelectorAll(":hover")], false).concat(m.glows([e])); const sig = m.sig(e); m.noGlow(false);
            return { el: m.desc(e), on: on.length, off: [...new Set(off)], sig };`);
          await away(); await sleep(150);
          if (!r) continue;
          tried++; if (r.on) lit++;
          for (const g of r.off) v.push(`${t}: hovered ${r.el}, no-glow: still glows — ${g}`);
          // the same computed style: the pixels decide (a slider's thumb and a native control's own shading are in no style)
          if (r.on && rest != null && r.sig === rest && !(await hoverShows(el, c))) v.push(`${t}: hovered ${r.el}, no-glow: looks the same as at rest — its hover shows only as a glow`);
        }
      }
      console.log(`        ${tried} controls hovered, ${lit} glowing on hover`);
      if (!lit) v.push(`nothing glowed on hover with glows on (${tried} hovered) — proved nothing`);
      return v;
    });

    // one of every kind of control, hovered with a pointer crossing it in steps (a magnet would lean, a one-shot play, a hold
    // turn), then each button pressed and slid off before the release (the squeeze, and no click); `seen` = what the judge
    // noted meanwhile (with motion off), `ran` = the animations running a moment after each (with motion on)
    const sweep = async (pages) => {
      const out = { hovered: [], seen: [], ran: 0 };
      for (const pg of pages) {
        await loadUi(); await tab(pg.tab); await away(); if (pg.pre) await page(pg.pre);
        if (pg.side) await click(pg.side, [], "right"); await sleep(700); await away();
        const n = await page(`const kind = (e) => e.tagName + "." + [...e.classList].filter((c) => !/^(on|active|hov|focused|selected|playing|open|lit)$/.test(c)).sort().join(".")
            + "|" + (e.querySelector("svg.lucide")?.getAttribute("class") ?? "") + "|" + (e.getAttribute("aria-label") ?? "");
          const seen = new Set(); window.__sw = [];
          for (const e of document.querySelectorAll("button, [role=button], .card, .pill, .pl-item, .srow, .side-tile, .side-sec, .ssection, .seg-opt, a[href]")) {
            if (!m.shown(e) || e.disabled || window.__sw.length >= 60) continue;
            const b = e.getBoundingClientRect(); if (b.width < 6 || b.height < 6 || b.bottom < 0 || b.top > innerHeight || b.right < 0 || b.left > innerWidth) continue;
            const k = kind(e); if (seen.has(k)) continue; seen.add(k); window.__sw.push(e); }
          window.__motionOffSeen && (window.__motionOffSeen.length = 0); return window.__sw.length;`);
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
            out.ran += await page(`return document.getAnimations().filter((a) => a.playState === "running").length;`);
            send({ type: "mouseMove", x: 700, y: 3, modifiers: ["leftButtonDown"] }); await sleep(40);
            send({ type: "mouseUp", x: 700, y: 3, button: "left", clickCount: 1 }); await sleep(150);
          } else out.ran += await page(`return document.getAnimations().filter((a) => a.playState === "running").length;`);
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
        { tab: "Browse", pre: `const p = [...document.querySelectorAll(".pill")].find((e) => /Workshop/.test(e.textContent) && e.checkVisibility()); p?.click();
            for (let i = 0; i < 50 && !document.querySelector(".scroll:not(.lib-scroll) .card:not(.skel-card)"); i++) await m.sleep(100); await m.sleep(400);`,
          side: `document.querySelector(".scroll:not(.lib-scroll) .card:not(.skel-card)")` }];
      try {
        const on = await sweep(PAGES.slice(0, 1));
        console.log(`        motion on, the Library: ${on.hovered.length} controls swept, ${on.ran} animations running after them`);
        if (!on.ran) v.push("motion on: the sweep started no animation either — proved nothing");
        for (const mode of ["off", "reduced"]) {
          if (mode === "off") await setSettings({ morphs: false }); else { await setSettings({ morphs: true }); await reducedMotion(true); }
          await loadUi();
          if (!(await page(`return document.documentElement.classList.contains("no-motion");`))) { v.push(`motion ${mode}: no :root.no-motion — proved nothing`); continue; }
          const r = await sweep(PAGES);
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
        const st = document.createElement("style"); st.textContent = "@keyframes mo-planted { from { transform: translateX(0) } to { transform: translateX(80px) } }"; document.head.append(st);
        const run = async () => {
          const a = mk("transition: transform .3s linear"); await m.sleep(50); a.style.transform = "translateX(80px)";
          const b = mk(""); await m.sleep(20); b.style.animation = "mo-planted .3s linear";
          const c = mk(""); c.animate([{ transform: "translateY(0)" }, { transform: "translateY(60px)" }], { duration: 300 });
          const d = mk(""); for (let i = 1; i <= 6; i++) { d.style.transform = "translateX(" + i * 10 + "px)"; await new Promise((r) => requestAnimationFrame(r)); }
          const g = mk(""); g.animate([{ opacity: 1 }, { opacity: 0.4 }], { duration: 300, iterations: Infinity });
          const f = mk("transition: opacity .3s linear, background-color .3s linear"); await m.sleep(50); f.style.opacity = "0.3"; f.style.backgroundColor = "var(--danger)";
          await m.sleep(400); for (const x of [a, b, c, d, f, g]) x.remove(); };
        root.classList.remove("no-motion"); await m.sleep(50); await run(); const on = window.__motionOffPlanted.splice(0);
        root.classList.add("no-motion"); await m.sleep(50); await run(); const off = window.__motionOffPlanted.splice(0);
        root.classList.toggle("no-motion", had); st.remove();
        return { on, off };`);
      if (!r) return ["no motion-off judge in the page (app/shell/motion-off-judge.js: run with --nightly) — proved nothing"];
      console.log(`        motion on: ${r.on.length} noted; motion off: ${J(r.off.map((x) => x.kind + " " + (x.prop ?? x.name ?? (x.props ?? []).join(","))))}`);
      if (r.on.length) v.push(`motion on: the judge noted ${J(r.on)} — it judges only with motion off`);
      for (const k of ["transition", "animation", "script animation", "script motion", "loop"]) if (!r.off.some((x) => x.kind === k)) v.push(`motion off: a slide by ${k} wasn't caught`);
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
