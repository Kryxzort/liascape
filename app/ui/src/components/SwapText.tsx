import { useEffect, useLayoutEffect, useRef, type ReactNode } from "react";
import { FADE_EXIT_MS, FADE_MS, useMotion } from "./motion";
import { softSpring, softSpringCss } from "./flipGlide";

// COOL: a line of text that changes in place without popping (design.md § Motion: content changes slide or cross-fade).
// `by` is what the line says it is (default: the text itself): when it changes, the old words leave upwards while the new
// ones rise in from below, and the box's visible edge glides from the old width to the new on the soft spring (the box,
// clipped on its sides, scales on X while its words take the inverse so they keep their size, as SideTitle's morphClip: transform
// only, the box takes its new width in layout at once so what follows it does not glide). The words under the same `by` (a number the user's own hand drags) change at once: direct manipulation
// never lags. Motion off: the old words fade out where they were and the new fade in over them, the box takes its width
// at once, nothing moves.
// The text in the DOM is always the true value: the leaving line is the box's ::before (content from data-prev, with an
// empty alternative text), so a reader, a copy and a test's textContent never see both.
// PERF: the old width comes from a ResizeObserver, the new one is read in the commit of the user's change (one layout, never
// per frame); everything animated is transform / scale / opacity: no layout per frame (probe-settings text:swap counts the
// page's layouts through the swap).
// `children`: what the line draws when it holds more than its words (a number easing inside them: "Downloading 42%"); `value`
// is still the words as they read, the leaving line's. `block`: a paragraph that wraps (a hint under a pick): the box is its
// container's width, so only the words leave and rise, nothing morphs; its height is the new words' at once, or with `hold`
// (every wording it can take) always its tallest wording's, so what sits below never moves by a line when a narrow window
// wraps one of them longer, nor the control the user is picking with. CSS alone does it (index.css .swaptxt-hold: each wording
// laid out unseen in the paragraph's own cell), so it holds at any width with nothing measured.
// Never for text being typed or selected. Guards: probe-settings text:swap:<on|off|reduced>, text:wrapHint
const RISE = "0.45em";
const LEAVE_MS = 200, IN_MS = 220, MORPH_STEPS = 32;

type Run = { ghost: Animation | null; line: Animation[]; morph: Animation[]; end: ReturnType<typeof setTimeout> | null };

export function SwapText({ value, by = value, className, block = false, hold, children }: {
  value: string; by?: string; className?: string; block?: boolean; hold?: string[]; children?: ReactNode;
}) {
  const motion = useMotion();
  const box = useRef<HTMLSpanElement>(null), line = useRef<HTMLSpanElement>(null);
  const was = useRef({ value, by });
  const width = useRef<number | null>(null);
  const run = useRef<Run>({ ghost: null, line: [], morph: [], end: null });

  // the box's own width at rest, from the observer (a new observation reports before the first paint, nothing forced)
  useEffect(() => {
    const el = box.current; if (!el) return;
    const ro = new ResizeObserver(([e]) => { width.current = e.borderBoxSize[0].inlineSize; });
    ro.observe(el);
    return () => ro.disconnect();
  }, []);
  useEffect(() => () => { if (run.current.end) clearTimeout(run.current.end); }, []);

  useLayoutEffect(() => {
    const old = was.current; was.current = { value, by };
    const el = box.current, ln = line.current, r = run.current;
    if (!el || !ln || old.by === by || old.value === value) return;
    // a swap still running: the words as drawn leave from how visible they are now
    const shown = r.ghost ? +getComputedStyle(ln).opacity : 1;
    // a swap still running: its edge as drawn (the box's width at rest times its scale now)
    const drawn = r.morph.length ? new DOMMatrix(getComputedStyle(el).transform).a : 1;
    const from = width.current == null ? null : width.current * drawn;
    for (const a of [r.ghost, ...r.morph, ...r.line]) a?.cancel();
    if (r.end) clearTimeout(r.end);
    el.setAttribute("data-prev", old.value);
    // a paragraph's leaving words wrap at the width they were drawn at, not the new one (a narrower box would fold them anew)
    if (block) { if (from != null) el.style.setProperty("--swap-w", `${from}px`); else el.style.removeProperty("--swap-w"); }
    r.ghost = el.animate(motion
      ? [{ opacity: shown, transform: "none" }, { opacity: 0, transform: `translateY(-${RISE})` }]
      : [{ opacity: shown }, { opacity: 0 }],
    { duration: motion ? LEAVE_MS : FADE_MS, easing: motion ? "ease-out" : "linear", fill: "forwards", pseudoElement: "::before" });
    r.line = [ln.animate([{ opacity: 0 }, { opacity: 1 }], { duration: motion ? IN_MS : FADE_MS, easing: "linear" })];
    r.morph = [];
    let hold = FADE_EXIT_MS;
    if (motion) {
      const { e, ms } = softSpringCss();
      hold = ms;
      r.line.push(ln.animate([{ transform: `translateY(${RISE})` }, { transform: "none" }], { duration: ms, easing: e }));
      const to = el.getBoundingClientRect().width;
      if (!block && from != null && Math.abs(to - from) > 0.5) {
        const { ease } = softSpring(), outer: Keyframe[] = [], inner: Keyframe[] = [];
        for (let i = 0; i <= MORPH_STEPS; i++) {
          const k = Math.max(0.01, (from + (to - from) * ease(i / MORPH_STEPS)) / to);
          outer.push({ transform: `scaleX(${k})` }); inner.push({ scale: `${1 / k} 1` });
        }
        const o = { duration: ms, easing: "linear" };
        r.morph = [el.animate(outer, o), ln.animate(inner, o), el.animate(inner, { ...o, pseudoElement: "::before" })];
      }
    }
    r.end = setTimeout(() => {
      r.end = null; r.morph = []; r.ghost?.cancel(); r.ghost = null; r.line = [];
      el.removeAttribute("data-prev"); el.style.removeProperty("--swap-w");
    }, hold + 30);
  }, [value, by, motion, block]);

  return (
    <span ref={box} className={`swaptxt${block ? " swaptxt-block" : ""}${hold ? " swaptxt-held" : ""}${className ? ` ${className}` : ""}`}>
      <span ref={line} className="swaptxt-line">{children ?? value}</span>
      {hold?.map((w) => <span key={w} className="swaptxt-hold" data-words={w} aria-hidden="true" />)}
    </span>
  );
}
