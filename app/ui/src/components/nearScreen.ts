import { useEffect, useState, type RefObject } from "react";

// PERF: whether a card is near its scroller's view: on screen, or within NEAR of it (a share of the scroller's height,
// above and below). A Browse card asks for its still only then (components/Card.tsx), not at Chromium's lazy-loading
// distance (1250-4000 px below the screen by connection type), whose stills far below the screen held the media origin's 6
// connections ahead of the cards on screen. One observer per scroller, not one per card: a scroll computes one batch.
// Guard: matrix browse:nearStills.
const NEAR = "50%";
type Seen = (on: boolean) => void;
const watchers = new Map<Element, Seen>();
const observers = new WeakMap<Element, IntersectionObserver>();
function observerFor(root: Element): IntersectionObserver {
  let io = observers.get(root);
  if (!io) {
    io = new IntersectionObserver((es) => { for (const e of es) watchers.get(e.target)?.(e.isIntersecting); },
      { root, rootMargin: `${NEAR} 0px` });
    observers.set(root, io);
  }
  return io;
}

// true while `ref`'s element is within NEAR of the view of its closest `scroller` ancestor (no such ancestor: always true,
// the browser's own lazy loading decides). `watch` false stops watching and keeps the last answer: PERF: a Browse card whose
// still is in has nothing left to do with it, and every change would re-render the card. Guard: probe-layout perf:browseCards
export function useNearScreen(ref: RefObject<Element | null>, scroller: string, watch = true): boolean {
  const [near, setNear] = useState(false);
  useEffect(() => {
    const el = ref.current, root = el?.closest(scroller);
    if (!el || !watch) return;
    if (!root) { setNear(true); return; }
    const io = observerFor(root);
    watchers.set(el, setNear);
    io.observe(el);
    return () => { watchers.delete(el); io.unobserve(el); };
  }, [ref, scroller, watch]);
  return near;
}
