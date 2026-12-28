// A FLIP for the room something left (design.md § Motion: position changes glide): `snapFlip` before the leaving element
// unmounts, `glideFlip` after — each tracked element that moved plays the difference back on transform. Positions are
// measured against each element's own parent, so a parent that moved and its child that moved with it never add up.
// Motion off: don't call it (siblings take their new place at once; the leaving element itself fades).
import { animateIn } from "./animateIn";

export type FlipSnap = Map<Element, { x: number; y: number }>;

function measure(root: Element, sel: string): FlipSnap {
  const m: FlipSnap = new Map();
  for (const el of root.querySelectorAll(sel)) {
    const p = el.parentElement; if (!p) continue;
    const r = el.getBoundingClientRect(), pr = p.getBoundingClientRect();
    m.set(el, { x: r.left - pr.left, y: r.top - pr.top });
  }
  return m;
}

export const snapFlip = (root: Element | null, sel: string): FlipSnap | null => (root ? measure(root, sel) : null);

let tok: { e: string; ms: number } | null = null;
function spring() {
  if (tok) return tok;
  const cs = getComputedStyle(document.documentElement);
  const dur = cs.getPropertyValue("--spring-soft-dur").trim(), e = cs.getPropertyValue("--spring-soft").trim();
  const t = { e: e || "ease-out", ms: (parseFloat(dur) || 0.5) * (dur.endsWith("ms") ? 1 : 1000) };
  if (e) tok = t; // the stylesheet is in: the tokens are :root constants from here on
  return t;
}
// PERF: the first read of the tokens is a computed-style read that lays out whatever is pending, so read them in the
// app's first frame (where the frame lays out anyway), not in the first glide's render or effect (OrderList renders with
// the spring while a page is being built: Settings' first visit forced a layout). Guard: probe-layout perf:tabs.
if (typeof requestAnimationFrame === "function") requestAnimationFrame(() => { spring(); });

// the soft spring as a CSS timing (`--spring-soft`) and its length in ms: a glide that CSS runs (a sortable's transition)
export const softSpringCss = () => spring();

// the same soft spring as an easing function of progress (framer's `ease`), for a framer `layout` morph that has to move
// as one with a glide: `--spring-soft` is a `linear()` of evenly spaced stops (index.css :root), read piecewise
let fn: { ease: (t: number) => number; ms: number } | null = null;
export function softSpring() {
  if (fn) return fn;
  const { e, ms } = spring();
  const pts = /^linear\((.*)\)$/s.exec(e)?.[1].split(",").map((x) => parseFloat(x)).filter(Number.isFinite) ?? [];
  const ease = pts.length < 2 ? (t: number) => 1 - (1 - t) * (1 - t) : (t: number) => {
    const x = Math.min(1, Math.max(0, t)) * (pts.length - 1), i = Math.min(pts.length - 2, Math.floor(x));
    return pts[i] + (pts[i + 1] - pts[i]) * (x - i);
  };
  fn = { ease, ms };
  return fn;
}

// one element (or one of its pseudo-elements, which a FLIP can't track) gliding back from `dy` px above its new place, on the
// same spring as glideFlip
export function glideY(el: Element, dy: number, pseudoElement?: string) {
  if (Math.abs(dy) < 0.5) return;
  const { e, ms } = spring();
  animateIn(el, [{ transform: `translateY(${dy}px)` }, { transform: "none" }], { duration: ms, easing: e, pseudoElement });
}

export function glideFlip(before: FlipSnap | null, root: Element | null, sel: string) {
  if (!before || !root) return;
  const { e, ms } = spring();
  for (const [el, now] of measure(root, sel)) {
    const was = before.get(el); if (!was) continue;
    const dx = was.x - now.x, dy = was.y - now.y;
    if (Math.abs(dx) < 0.5 && Math.abs(dy) < 0.5) continue;
    animateIn(el, [{ transform: `translate(${dx}px, ${dy}px)` }, { transform: "none" }], { duration: ms, easing: e });
  }
}
