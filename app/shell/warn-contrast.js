// Is every warning readable, and every green and red word? The probes that put one on screen call this in that state: in every
// theme of GET /themes its own colour is judged against the pixels behind it (the page captured with its ink transparent, so a
// translucent fill, a gradient or a picture under it counts as it is drawn): 4.5:1 for words, 3:1 for a glyph. Settings' wallpaper
// (.settings-bg) is hidden for it: its cards are half see-through on purpose, so there the picture decides, not the theme.
//   v.push(...await warnReads(win, "trash", { "the refused reason": ".trash-why.refused", "its glyph": "svg.x" }));
// `{ lightOnly: true }` demands it of the light themes alone and only logs the dark ones' worst: --success and --danger written as
// words, whose dark values are the palettes' own. Words on a fill of theirs pass in every theme.
// One cell a kind of warning and ground is enough (a dialog's words, a card's chip, Settings' notice): the colour is one token.
// A selector that matches nothing shown fails ("proved nothing"). Logs each one's contrast in Latte and Mocha and its worst
// theme; shots <LIASCAPE_OUT>/warn-<name>-{latte,mocha}.png. The themes are put on the page alone (its --vars), never saved.
const fs = require("fs");
const path = require("path");
const { authHeaders } = require("./api-auth");

const TEXT = 4.5, ICON = 3;
const VARS = { "--bg-base": "bgBase", "--bg-mantle": "bgMantle", "--bg-crust": "bgCrust", "--surface0": "surface0", "--surface1": "surface1",
  "--surface2": "surface2", "--text": "textColor", "--subtext": "subtext", "--muted": "muted", "--accent": "accent", "--accent-fg": "accentFg",
  "--accent-hover": "accentHover", "--danger": "danger", "--danger-bg": "dangerBg", "--success": "success", "--warn": "warn" };
const SHOTS = { latte: "Catppuccin Latte", mocha: "Catppuccin Mocha" };

const lum = (c) => { const f = (x) => { x /= 255; return x <= 0.04045 ? x / 12.92 : ((x + 0.055) / 1.055) ** 2.4; }; return 0.2126 * f(c[0]) + 0.7152 * f(c[1]) + 0.0722 * f(c[2]); };
const ratio = (a, b) => { const [hi, lo] = [lum(a), lum(b)].sort((x, y) => y - x); return (hi + 0.05) / (lo + 0.05); };
function rgba(s) {
  const n = (s.match(/[\d.]+(?:e-?\d+)?/g) ?? []).map(Number);
  if (/^rgba?\(/.test(s)) return [n[0], n[1], n[2], n[3] ?? 1];
  if (/^color\(srgb /.test(s)) return [n[0] * 255, n[1] * 255, n[2] * 255, n[3] ?? 1];
  if (/^oklch\([01] 0 /.test(s)) return [n[0] * 255, n[0] * 255, n[0] * 255, n[3] ?? 1]; // the black or white ink on a --success / --danger fill
  throw new Error(`warn-contrast can't read the colour ${s}`);
}

// `ink` hides the warnings' own ink (their words, strokes and glow), keeping a glyph's fill: that is its ground
let step = 0; // each capture's own mark in the page's corner: a capture without it is an older frame
const PAGE = `window.__wc = window.__wc ?? {
  frame: () => new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r))),
  start(sels) {
    const shown = (e) => e.checkVisibility({ visibilityProperty: true });
    this.els = sels.map((s) => [...document.querySelectorAll(s)].find(shown) ?? null);
    this.root = document.documentElement; this.css = this.root.style.cssText; this.light = this.root.classList.contains("theme-light");
    this.style = document.createElement("style");
    this.style.textContent = "*, *::before, *::after { transition: none !important; } [data-wc], [data-wc] * { color: transparent !important; filter: none !important; text-shadow: none !important; } :root:has([data-wc]) .settings-bg { visibility: hidden !important; }";
    document.head.append(this.style);
    this.mark = document.createElement("i"); this.mark.style.cssText = "position: fixed; left: 0; top: 0; width: 6px; height: 6px; z-index: 2147483647; pointer-events: none"; document.body.append(this.mark);
    for (const e of this.els) if (e) { const r = e.getBoundingClientRect(); if (r.top < 0 || r.bottom > innerHeight) e.scrollIntoView({ block: "center", behavior: "instant" }); }
    return this.els.map((e) => !!e);
  },
  settled() { const at = this.els.map((e) => { const r = e.getBoundingClientRect(); return [r.x, r.y]; }).join(), moved = at !== this.at; this.at = at; return !moved && this.els.every((e) => { for (let x = e; x; x = x.parentElement) if (x.getAnimations().some((a) => a.playState === "running" && a.effect?.getComputedTiming().endTime !== Infinity)) return false; return true; }); },
  theme(vars, light) { this.ink(true); for (const [k, c] of Object.entries(vars)) this.root.style.setProperty(k, c); this.root.classList.toggle("theme-light", light); },
  stamp(c) { this.mark.style.background = "rgb(" + c + ")"; },
  ink(on) { for (const e of this.els) if (e) { if (on) e.removeAttribute("data-wc"); else e.setAttribute("data-wc", ""); } },
  read() { return this.els.map((e) => {
    if (!e) return null;
    let op = 1; for (let x = e; x; x = x.parentElement) op *= +getComputedStyle(x).opacity;
    const svg = e.tagName.toLowerCase() === "svg", box = e.getBoundingClientRect();
    let rects = [box];
    if (!svg) { const w = document.createTreeWalker(e, NodeFilter.SHOW_TEXT), r = document.createRange(); rects = []; while (w.nextNode()) { r.selectNodeContents(w.currentNode); rects.push(...r.getClientRects()); } }
    return { svg, op, color: getComputedStyle(e).color, box: [box.left, box.top, box.right, box.bottom], rects: rects.map((r) => [r.left, r.top, r.right, r.bottom]) };
  }); },
  end() { this.ink(true); this.style.remove(); this.mark.remove(); this.root.style.cssText = this.css; this.root.classList.toggle("theme-light", this.light); delete window.__wc; },
}; true`;

async function warnReads(win, name, kinds, { lightOnly = false } = {}) {
  const js = (code) => win.webContents.executeJavaScript(code), v = [];
  // `still`: wait for two captures alike (a tile drawn late), at most 10: a clip may be playing beside the warning
  const capture = async (still) => {
    const c = [(++step * 40) % 256, (step * 24) % 256, 128];
    await js(`(async () => { window.__wc.stamp("${c}"); await window.__wc.frame(); })()`);
    let last = null, seen = 0;
    for (let i = 0; i < 40; i++) {
      const img = await win.webContents.capturePage(), px = img.toBitmap(), o = (img.getSize().width * 2 + 2) * 4;
      if (c.every((x, j) => Math.abs(px[o + 2 - j] - x) <= 2)) { if (!still || last?.equals(px) || ++seen >= 10) return { img, px }; last = px; }
      await new Promise((r) => setTimeout(r, 15));
    }
    throw new Error("the page never drew the frame to judge");
  };
  const labels = Object.keys(kinds), themes = await (await fetch(`${process.env.LIASCAPE_URL}/themes`, { headers: authHeaders({}) })).json();
  if (!themes.length) return ["GET /themes is empty — the warnings' contrast proved nothing"];
  await js(PAGE);
  try {
    const found = await js(`window.__wc.start(${JSON.stringify(Object.values(kinds))})`);
    found.forEach((f, i) => { if (!f) v.push(`${labels[i]}: nothing shown for ${kinds[labels[i]]} — its contrast proved nothing`); });
    if (v.length) return v;
    for (let i = 0; i < 40 && !(await js(`window.__wc.settled()`)); i++) await new Promise((r) => setTimeout(r, 50));
    const got = labels.map(() => []);
    for (const t of themes) {
      const vars = Object.fromEntries(Object.entries(VARS).map(([k, f]) => [k, t[f]]));
      const light = lum([1, 3, 5].map((i) => parseInt(t.bgBase.slice(i, i + 2), 16))) > 0.4; // app/ui/src/themeLight.ts
      const els = await js(`(async () => { const w = window.__wc; w.theme(${JSON.stringify(vars)}, ${light}); await w.frame(); const r = w.read(); return { r, vw: innerWidth, vh: innerHeight }; })()`);
      const file = Object.keys(SHOTS).find((k) => SHOTS[k] === t.name);
      if (file) {
        const b = els.r.map((e) => e.box), x0 = Math.min(...b.map((r) => r[0])), y0 = Math.min(...b.map((r) => r[1])), x1 = Math.max(...b.map((r) => r[2])), y1 = Math.max(...b.map((r) => r[3]));
        const span = (a, z, min, max) => { const len = Math.min(max, Math.max(min, z - a + 80)), at = Math.min(Math.max(0, (a + z - len) / 2), max - len); return [Math.floor(at), Math.floor(len)]; };
        const [x, width] = span(x0, x1, 440, els.vw), [y, height] = span(y0, y1, 170, els.vh);
        const { img } = await capture(false), k = img.getSize().width / els.vw, crop = { x, y, width, height };
        for (const j in crop) crop[j] = Math.floor(crop[j] * k);
        fs.writeFileSync(path.join(process.env.LIASCAPE_OUT, `warn-${name}-${file}.png`), img.crop(crop).toPNG());
      }
      await js(`(async () => { window.__wc.ink(false); await window.__wc.frame(); })()`);
      const { img, px } = await capture(true), size = img.getSize(), k = size.width / els.vw; // BGRA
      els.r.forEach((e, i) => {
        // a glyph: what its middle stands on (a filled one: its fill); words: every pixel of their boxes, the worst but for the
        // few an edge or a rounded corner leaves there
        const mid = [e.box[0] + (e.box[2] - e.box[0]) * 0.5, e.box[1] + (e.box[3] - e.box[1]) * 0.6];
        const areas = e.svg ? [[mid[0] - 1, mid[1] - 1, mid[0] + 1, mid[1] + 1]] : e.rects, all = [], [r, g, b, a] = rgba(e.color), al = a * e.op;
        for (const [l, tp, rt, bt] of areas) for (let y = Math.max(0, Math.round(tp * k)); y < Math.min(size.height, Math.round(bt * k)); y++) for (let x = Math.max(0, Math.round(l * k)); x < Math.min(size.width, Math.round(rt * k)); x++) {
          const o = (y * size.width + x) * 4, bg = [px[o + 2], px[o + 1], px[o]];
          all.push(ratio([r, g, b].map((c, j) => c * al + bg[j] * (1 - al)), bg));
        }
        all.sort((x, y) => x - y);
        got[i].push([t.name, all.length ? all[Math.floor(all.length * 0.05)] : 0, light]);
      });
      els.r.forEach((e, i) => { if (t === themes[0]) got[i].need = e.svg ? ICON : TEXT; });
    }
    got.forEach((g, i) => {
      const of = (n) => g.find(([t]) => t === n)?.[1].toFixed(2), byC = [...g].sort((a, b) => a[1] - b[1]), held = lightOnly ? byC.filter((x) => x[2]) : byC, low = held.filter(([, c]) => c < g.need), worst = held[0];
      if (!worst) { v.push(`${labels[i]}: no light theme — its contrast proved nothing`); return; }
      const dark = lightOnly ? `; the dark themes' worst, not held to it: ${byC.filter((x) => !x[2]).slice(0, 3).map(([t, c]) => `${t} ${c.toFixed(2)}`).join(", ")}` : "";
      console.log(`        contrast, ${labels[i]}: Latte ${of(SHOTS.latte)}, Mocha ${of(SHOTS.mocha)}, worst ${worst[1].toFixed(2)} (${worst[0]}), want ${g.need}${dark}`);
      if (low.length) v.push(`${labels[i]} is hard to read (want ${g.need}:1): ${low.map(([t, c]) => `${t} ${c.toFixed(2)}`).join(", ")}`);
    });
  } finally { await js(`window.__wc?.end(); true`); }
  return v;
}
module.exports = { warnReads };
