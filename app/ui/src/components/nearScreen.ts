import { useEffect, useState, type RefObject } from "react";

// PERF: whether a card is near its scroller's view: on screen, or within NEAR of it (a share of the scroller's height,
// above and below). A Browse card asks for its still only then (components/Card.tsx), not at Chromium's lazy-loading
// distance (1250-4000 px below the screen by connection type), whose stills far below the screen held the media origin's 6
// connections ahead of the cards on screen. One observer per scroller, not one per card: a scroll computes one batch.
// Guard: matrix browse:nearStills.
const NEAR = "50%";
type Seen = (on: boolean) => void;
const watchers = new Map<Element, Set<Seen>>();
const observers = new WeakMap<Element, IntersectionObserver>();
function observerFor(root: Element): IntersectionObserver {
  let io = observers.get(root);
  if (!io) {
    io = new IntersectionObserver((es) => { for (const e of es) watchers.get(e.target)?.forEach((seen) => seen(e.isIntersecting)); },
      { root, rootMargin: `${NEAR} 0px` });
    observers.set(root, io);
  }
  return io;
}

// calls `seen` with whether `el` is near its closest `scroller` ancestor's view, now and on every change (no such ancestor:
// true, once); → stops watching. A second watcher of an element hears only the changes.
export function watchNear(el: Element, scroller: string, seen: Seen): () => void {
  const root = el.closest(scroller);
  if (!root) { seen(true); return () => {}; }
  const io = observerFor(root);
  const all = watchers.get(el) ?? new Set();
  watchers.set(el, all.add(seen));
  io.observe(el);
  return () => { all.delete(seen); if (!all.size) { watchers.delete(el); io.unobserve(el); } };
}

// true while `ref`'s element is within NEAR of the view of its closest `scroller` ancestor (no such ancestor: always true,
// the browser's own lazy loading decides). `watch` false stops watching and keeps the last answer: PERF: a Browse card whose
// still is in has nothing left to do with it, and every change would re-render the card. Guard: probe-layout perf:browseCards
export function useNearScreen(ref: RefObject<Element | null>, scroller: string, watch = true): boolean {
  const [near, setNear] = useState(false);
  useEffect(() => {
    const el = ref.current;
    return el && watch ? watchNear(el, scroller, setNear) : undefined;
  }, [ref, scroller, watch]);
  return near;
}
