import { useEffect, useLayoutEffect, useRef, type RefObject } from "react";
import { softSpringCss } from "../components/flipGlide";

// The top bar's height, morphing on the soft spring when its status slot gains or loses its words (design.md § Motion: size
// changes morph). Below 761 px the bar wraps in whole rows and an empty slot has no box (index.css § narrow windows), so the
// words add or take a whole row at once; this plays that row in and out as a height animation on the bar, clipped while it
// runs so the row comes into view as the bar grows. From 761 px the bar keeps its one height and nothing plays.
// Same method as Settings' watched-folders card: the last drawn height comes from a ResizeObserver (no layout read while
// nothing changes), the new one is read once in the commit that changed `shown`, an animation in flight is cancelled first
// (its frame would be read as the new height). PERF: the page lays out each frame for the spring's 500 ms, only on this
// change. Motion off: no glide, the bar takes its new height at once while the words fade (index.css `.st-layer`).
// Guard: probe-logo logo:topbar:glide:*
export function useTopbarGlide(slot: RefObject<HTMLElement | null>, shown: boolean, motion: boolean) {
  const drawn = useRef(0), was = useRef<boolean | null>(null), glide = useRef<Animation | null>(null);
  useEffect(() => {
    const bar = slot.current?.closest(".topbar");
    if (!bar) return;
    const ro = new ResizeObserver((es) => { const b = es[es.length - 1].borderBoxSize?.[0]; if (b) drawn.current = b.blockSize; });
    ro.observe(bar);
    return () => ro.disconnect();
  }, [slot]);
  useLayoutEffect(() => {
    const before = was.current;
    was.current = shown;
    const bar = slot.current?.closest<HTMLElement>(".topbar"), from = drawn.current;
    if (!motion) glide.current?.cancel(); // motion turned off mid-glide: the bar takes its height at once
    if (before === null || before === shown || !motion || !bar || !from) return;
    glide.current?.cancel();
    const to = bar.offsetHeight;
    if (Math.abs(to - from) < 0.5) return;
    const { e, ms } = softSpringCss();
    glide.current = bar.animate([{ height: `${from}px`, overflow: "hidden" }, { height: `${to}px`, overflow: "hidden" }], { duration: ms, easing: e });
  }, [slot, shown, motion]);
}
