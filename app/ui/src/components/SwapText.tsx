import { useEffect, useLayoutEffect, useRef } from "react";
import { FADE_EXIT_MS, FADE_MS, useMotion } from "./motion";
import { softSpringCss } from "./flipGlide";

// COOL: a line of text that changes in place without popping (design.md § Motion: content changes slide or cross-fade).
// `by` is what the line says it is (default: the text itself): when it changes, the old words leave upwards while the new
// ones rise in from below, and the box morphs from the old width to the new on the soft spring, so what follows the line
// glides with it. The words under the same `by` (a number the user's own hand drags) change at once: direct manipulation
// never lags. Motion off: the old words fade out where they were and the new fade in over them, the box takes its width
// at once, nothing moves.
// The text in the DOM is always the true value: the leaving line is the box's ::before (content from data-prev, with an
// empty alternative text), so a reader, a copy and a test's textContent never see both.
// PERF: the old width comes from a ResizeObserver, the new one is read in the commit of the user's change (one layout, never
// per frame); the morph animates the box's own width (a short line: the room it leaves is the point, what follows glides
// with it), the lines only transform / opacity.
// Never for text being typed or selected. Guard: probe-settings text:swap:<on|off|reduced>
const RISE = "0.45em";
const LEAVE_MS = 200, IN_MS = 220;

type Run = { ghost: Animation | null; line: Animation[]; morph: Animation | null; end: ReturnType<typeof setTimeout> | null };

export function SwapText({ value, by = value, className }: { value: string; by?: string; className?: string }) {
  const motion = useMotion();
  const box = useRef<HTMLSpanElement>(null), line = useRef<HTMLSpanElement>(null);
  const was = useRef({ value, by });
  const width = useRef<number | null>(null);
  const run = useRef<Run>({ ghost: null, line: [], morph: null, end: null });

  // the box's own width at rest, from the observer (a new observation reports before the first paint, nothing forced)
  useEffect(() => {
    const el = box.current; if (!el) return;
    const ro = new ResizeObserver(([e]) => { if (!run.current.morph) width.current = e.borderBoxSize[0].inlineSize; });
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
    const from = r.morph ? el.getBoundingClientRect().width : width.current;
    for (const a of [r.ghost, r.morph, ...r.line]) a?.cancel();
    if (r.end) clearTimeout(r.end);
    el.setAttribute("data-prev", old.value);
    r.ghost = el.animate(motion
      ? [{ opacity: shown, transform: "none" }, { opacity: 0, transform: `translateY(-${RISE})` }]
      : [{ opacity: shown }, { opacity: 0 }],
    { duration: motion ? LEAVE_MS : FADE_MS, easing: motion ? "ease-out" : "linear", fill: "forwards", pseudoElement: "::before" });
    r.line = [ln.animate([{ opacity: 0 }, { opacity: 1 }], { duration: motion ? IN_MS : FADE_MS, easing: "linear" })];
    r.morph = null;
    let hold = FADE_EXIT_MS;
    if (motion) {
      const { e, ms } = softSpringCss();
      hold = ms;
      el.setAttribute("data-swap", "");
      r.line.push(ln.animate([{ transform: `translateY(${RISE})` }, { transform: "none" }], { duration: ms, easing: e }));
      const to = el.getBoundingClientRect().width;
      width.current = to; // the observer skips the morph's frames, and the width it ends on is no change for it to report
      if (from != null && Math.abs(to - from) > 0.5)
        r.morph = el.animate([{ width: `${from}px` }, { width: `${to}px` }], { duration: ms, easing: e });
    }
    r.end = setTimeout(() => {
      r.end = null; r.morph = null; r.ghost?.cancel(); r.ghost = null; r.line = [];
      el.removeAttribute("data-prev"); el.removeAttribute("data-swap");
    }, hold + 30);
  }, [value, by, motion]);

  return <span ref={box} className={`swaptxt${className ? ` ${className}` : ""}`}><span ref={line} className="swaptxt-line">{value}</span></span>;
}
