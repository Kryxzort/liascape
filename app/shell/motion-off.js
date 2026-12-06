// Motion-off checks shared by the probes. With "Smooth window animations" off or prefers-reduced-motion (:root.no-motion,
// useMotion() false) nothing moves and what appears, leaves or swaps fades in place on opacity alone, briefly
// (docs/decisions.md § "Fade, never move, with motion off"; app/ui/src/components/motion.ts FADE_MS, index.css --fade-dur).
//   SAMPLE(sels, ms)  in-page source of an expression: a Promise of { <name>: [[t, op, x, y, w, h] | [t, null], …] }, one
//                     entry per frame for `ms`, for each selector's first rendered match — `op` its opacity as seen (the product up
//                     the tree), the box as drawn (transforms included); null = absent or not rendered
//   judge(name, frames, opts)  what's wrong with one element's frames: it moved or resized while shown (`still`, default on;
//                     `size: false` lets the height / width follow content), it popped in (`appear`: no in-between opacity
//                     frame before full) or out (`leave`: none between its last full frame and gone), a fade longer than
//                     `maxMs`; an appear / leave that never happened in the sample "proved nothing"
//   OPACITY_ONLY      in-page source of a function (el) => the properties its running animations (subtree) animate other
//                     than opacity — [] when it only fades
const FADE_MS = 120;
const SAMPLE = (sels, ms = 900) => `(() => new Promise((res) => { const S = ${JSON.stringify(sels)}, out = {}; for (const k in S) out[k] = [];
  const t0 = performance.now();
  const f = () => { const t = Math.round(performance.now() - t0);
    for (const k in S) { const e = [...document.querySelectorAll(S[k])].find((x) => x.getClientRects().length);
      if (!e) { out[k].push([t, null]); continue; }
      let op = 1; for (let x = e; x && x.nodeType === 1; x = x.parentElement) op *= +getComputedStyle(x).opacity;
      const r = e.getBoundingClientRect(); out[k].push([t, +op.toFixed(3), +r.x.toFixed(1), +r.y.toFixed(1), +r.width.toFixed(1), +r.height.toFixed(1)]); }
    if (t < ${ms}) requestAnimationFrame(f); else res(out); };
  requestAnimationFrame(f); }))()`;
const OPACITY_ONLY = `((el) => { const props = new Set(); for (const a of el.getAnimations({ subtree: true })) { if (a.effect?.target?.matches?.("img, video")) continue;
  for (const k of a.effect?.getKeyframes?.() ?? []) for (const p of Object.keys(k)) if (!["offset", "easing", "composite", "computedOffset", "opacity"].includes(p)) props.add(p); }
  return [...props]; })`;
const vis = (f) => f[1] != null && f[1] > 0.02;
const full = (f) => f[1] != null && f[1] >= 0.95;
function judge(name, fr, { appear = false, leave = false, still = true, size = true, maxMs = 300 } = {}) {
  const v = [], J = JSON.stringify;
  if (!fr?.length || !fr.some(vis)) return [`${name}: never shown — proved nothing`];
  if (still) {
    let n = 0, ex = null;
    for (let i = 1; i < fr.length; i++) {
      const a = fr[i - 1], b = fr[i];
      if (a[1] == null || b[1] == null) continue;
      const d = Math.max(Math.abs(b[2] - a[2]), Math.abs(b[3] - a[3]), size ? Math.abs(b[4] - a[4]) : 0, size ? Math.abs(b[5] - a[5]) : 0);
      if (d > 0.75) { n++; ex ??= [a, b]; }
    }
    if (n) v.push(`${name}: moved or resized in ${n} frames (${J(ex)})`);
  }
  if (appear) {
    const i = fr.findIndex(vis);
    if (i === 0 && full(fr[0])) v.push(`${name}: already shown when the sampling began — proved nothing`);
    else {
      const j = fr.findIndex((f, k) => k >= i && full(f));
      const mid = fr.slice(i, j < 0 ? undefined : j).filter((f) => vis(f) && !full(f)).length;
      if (!mid) v.push(`${name}: popped in — no in-between opacity frame (${J(fr.slice(Math.max(0, i - 1), i + 2))})`);
      else if (j > 0 && fr[j][0] - fr[Math.max(0, i - 1)][0] > maxMs) v.push(`${name}: the fade in took ${fr[j][0] - fr[Math.max(0, i - 1)][0]} ms (want ≈ ${FADE_MS})`);
    }
  }
  if (leave) {
    const l = fr.findLastIndex(vis);
    if (l === fr.length - 1) v.push(`${name}: still shown when the sampling ended — proved nothing`);
    else {
      const f0 = fr.findLastIndex((f, k) => k <= l && full(f));
      const mid = fr.slice(f0 + 1, l + 1).filter((f) => vis(f) && !full(f)).length;
      if (!mid) v.push(`${name}: popped out — no in-between opacity frame (${J(fr.slice(Math.max(0, l - 1), l + 2))})`);
      else if (f0 >= 0 && fr[l + 1][0] - fr[f0][0] > maxMs) v.push(`${name}: the fade out took ${fr[l + 1][0] - fr[f0][0]} ms (want ≈ ${FADE_MS})`);
    }
  }
  return v;
}
// a one-line summary of a frame series for the log: the opacities seen, in order, collapsed
const brief = (fr) => (fr ?? []).map((f) => (f[1] == null ? "-" : f[1].toFixed(2))).filter((x, i, a) => i === 0 || x !== a[i - 1]).slice(0, 14).join(" ");

// What may change over time with motion off: fades (opacity) and the properties that only recolour. Anything else animated
// (transform, translate, scale, rotate, a size, a position, a clip, a mask) is a slide, zoom, morph, tilt or spring.
const STILL_PROPS = ["opacity", "visibility", "color", "background-color", "border-color", "border-top-color", "border-right-color",
  "border-bottom-color", "border-left-color", "outline-color", "fill", "stroke", "stop-color", "flood-color", "box-shadow", "text-shadow",
  "filter", "caret-color", "accent-color", "text-decoration-color", "column-rule-color", "background-image"];
// what may move with motion off: progress — the spinner (the one loop: .claude/rules/ui/design.md § Motion off) and a progress
// bar's fill, which steps to each new value
const MAY_MOVE = ".side-sub-spin, .lucide-loader-circle, .lucide-loader-circle *, .libops-fill, [role=progressbar], [role=progressbar] *";
// WATCH: in-page source of the nightly judge's recorder (app/shell/motion-off-judge.js installs it in every page a probe
// loads). While :root.no-motion is set it notes every animation that moves something: a CSS transition or animation of a
// property outside STILL_PROPS, a loop of anything (a pulse: no loop but the spinner), a script's element.animate() of one
// (framer-motion's hardware path), a loop that was already running when the class was set, and a script moving an element frame by frame through its inline style (framer's JS
// path, a hand-rolled FLIP, a magnet): 3+ different transforms / positions on one element within 400 ms, unless a pointer
// button is held (a drag follows the pointer) or the page just scrolled. Each one goes to the console as
// `[motion-off] {json}` and into window.__motionOffSeen; an element marked data-motion-off-planted (the judge's own check,
// probe-look judge:planted) goes to window.__motionOffPlanted instead.
const WATCH = `(() => { if (window.__motionOffWatch) return; window.__motionOffWatch = true; window.__motionOffPlanted = []; window.__motionOffSeen = [];
  const STILL = new Set(${JSON.stringify(STILL_PROPS)}), MAY = ${JSON.stringify(MAY_MOVE)};
  const off = () => document.documentElement.classList.contains("no-motion");
  // a keyframe's own bookkeeping (offset, easing, composite, computedOffset) is no property; names in CSS spelling
  const META = new Set(["offset", "easing", "composite", "computed-offset"]);
  const moving = (props) => [...new Set(props.map((p) => p.replace(/[A-Z]/g, (c) => "-" + c.toLowerCase())))].filter((p) => !STILL.has(p) && !p.startsWith("--") && !META.has(p));
  const animated = (a) => (a?.effect?.getKeyframes?.() ?? []).flatMap((k) => Object.keys(k));
  const desc = (e) => { if (!e || e.nodeType !== 1) return String(e); const c = [...e.classList].slice(0, 3).map((x) => "." + x).join("");
    const l = e.getAttribute("aria-label") || e.getAttribute("data-title") || ""; return e.tagName.toLowerCase() + (e.id ? "#" + e.id : "") + c + (l ? "[" + l.slice(0, 40) + "]" : ""); };
  const path = (e) => { const p = []; for (let x = e?.parentElement; x && p.length < 3 && x !== document.body; x = x.parentElement) p.push(desc(x)); return p.join(" < "); };
  const report = (o, e) => { if (e?.closest?.("[data-motion-off-planted]")) { window.__motionOffPlanted.push(o); return; }
    if (window.__motionOffSeen.length < 200) window.__motionOffSeen.push({ ...o, el: desc(e) });
    try { console.debug("[motion-off] " + JSON.stringify({ ...o, el: desc(e), in: path(e), url: location.pathname + location.hash })); } catch { /* a page going away */ } };
  const mayMove = (e) => !!e?.closest?.(MAY);
  // a background's position or size moves only a picture: with none (a plain fill) nothing is seen to move
  const unseen = (e, ps, p) => /^background-(position|size)/.test(p) && getComputedStyle(e, ps || null).backgroundImage === "none";
  // the event comes a frame after the transition began: one begun with motion on that motion off then cancelled (its
  // transition: none) is gone by now; and an element at opacity 0 that isn't fading in moves where no one sees it
  // an element's own animations, its ::before / ::after ones too: el.getAnimations() holds none of a pseudo-element's, only
  // { subtree: true } does, and it brings the descendants' along
  const ownAnims = (el) => (el.getAnimations?.({ subtree: true }) ?? []).filter((x) => x.effect?.target === el);
  const live = (ev) => { const ps = ev.pseudoElement || null, as = ownAnims(ev.target);
    const mine = (p) => as.find((a) => a.transitionProperty === p && (a.effect?.pseudoElement ?? null) === ps && a.playState !== "idle");
    if (!mine(ev.propertyName)) return false;
    const cs = getComputedStyle(ev.target, ps);
    // opacity isn't inherited: a pseudo-element can read 1 under a host at 0, so the host's own fade counts as well
    const host = ps ? getComputedStyle(ev.target) : null;
    const hostHidden = host && +host.opacity === 0 && !as.some((a) => a.transitionProperty === "opacity" && !a.effect?.pseudoElement && a.playState !== "idle");
    return !(+cs.opacity === 0 && !mine("opacity")) && !hostHidden && cs.visibility !== "hidden"; };
  document.addEventListener("transitionrun", (ev) => { if (!off() || mayMove(ev.target) || !moving([ev.propertyName]).length || unseen(ev.target, ev.pseudoElement, ev.propertyName) || !live(ev)) return;
    report({ kind: "transition", prop: ev.propertyName, pseudo: ev.pseudoElement || undefined }, ev.target); }, true);
  document.addEventListener("animationstart", (ev) => { if (!off() || mayMove(ev.target)) return;
    const a = ownAnims(ev.target).find((x) => x.animationName === ev.animationName && (x.effect?.pseudoElement ?? "") === (ev.pseudoElement ?? ""));
    const props = moving(animated(a));
    if (props.length) report({ kind: "animation", name: ev.animationName, props, pseudo: ev.pseudoElement || undefined }, ev.target);
    else if (a?.effect?.getComputedTiming?.().iterations === Infinity) report({ kind: "loop", name: ev.animationName, pseudo: ev.pseudoElement || undefined }, ev.target); }, true);
  const animate = Element.prototype.animate;
  Element.prototype.animate = function (kf, opts) { const a = animate.call(this, kf, opts);
    try { if (off() && !mayMove(this)) { const d = a.effect?.getComputedTiming?.().duration ?? 0;
      const props = moving(animated(a));
      if (props.length && d > 0) report({ kind: "script animation", props, ms: Math.round(d) }, this);
      else if (a.effect?.getComputedTiming?.().iterations === Infinity) report({ kind: "loop", ms: Math.round(d) }, this); } } catch { /* never break the page */ }
    return a; };
  // motion going off (the page starting with it, the setting switched): a loop still running a moment later was left running
  // (no start event tells of it); anything that ends is on its way out
  let wasOff = false;
  const turned = () => { const o = off(); if (o === wasOff) return; wasOff = o; if (!o) return;
    setTimeout(() => { if (!off()) return; for (const a of document.getAnimations()) { const e = a.effect?.target; if (a.playState !== "running" || mayMove(e) || a.effect.getComputedTiming().iterations !== Infinity) continue;
      report({ kind: "loop", name: a.animationName, props: moving(animated(a)), pseudo: a.effect.pseudoElement || undefined }, e); } }, 500); };
  new MutationObserver(turned).observe(document.documentElement, { attributes: true, attributeFilter: ["class"] }); turned();
  let held = 0, scrolled = 0; const seen = new WeakMap(), told = new WeakSet();
  addEventListener("pointerdown", () => { held++; }, true); addEventListener("pointerup", () => { held = Math.max(0, held - 1); }, true);
  addEventListener("pointercancel", () => { held = 0; }, true); addEventListener("blur", () => { held = 0; });
  addEventListener("scroll", () => { scrolled = performance.now(); }, true); addEventListener("wheel", () => { scrolled = performance.now(); }, true);
  const POS = ["transform", "translate", "scale", "rotate", "left", "top", "right", "bottom"];
  new MutationObserver((ms) => { if (!off() || held || performance.now() - scrolled < 300) return; const now = performance.now();
    for (const m of ms) { const e = m.target; if (mayMove(e)) continue;
      const v = POS.map((p) => e.style.getPropertyValue(p)).join("|"); if (!v.replace(/\\|/g, "")) continue;
      const s = (seen.get(e) ?? []).filter((x) => now - x.t < 400); if (s.at(-1)?.v !== v) s.push({ t: now, v }); seen.set(e, s);
      if (s.length >= 3 && !told.has(e)) { told.add(e); report({ kind: "script motion", values: s.slice(0, 4).map((x) => x.v.replace(/\\|+/g, " ").trim()) }, e); } } })
    .observe(document.documentElement, { subtree: true, attributes: true, attributeFilter: ["style"] });
  true; })()`;
module.exports = { FADE_MS, SAMPLE, OPACITY_ONLY, judge, brief, STILL_PROPS, MAY_MOVE, WATCH };
