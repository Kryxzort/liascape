import { useEffect, useState, type RefObject } from "react";
import { holdWhileFast, scrollingFast } from "./fastScroll";

// Settings → Look & feel → "Not hovered" reaching "video" for an item (components/mediaAssets.ts usePreviewKinds): a library
// card / playlist-bar item plays its video without a hover (components/MotionThumb.tsx; a hover hands it over to the real
// file). Every such item ON SCREEN plays, no cap; what keeps it bounded is that nothing else does:
//   - only an item on screen plays (one shared IntersectionObserver; scrolled away, or its page hidden behind another
//     tab, = the <video> unmounts and its decoder goes),
//   - none while the window is backgrounded or unfocused (`appActive`: mediaAssets.ts useIdleOrder reaches only "image" then),
//   - none starts or stops while a wheel glide or a native scroll moves the list fast: it waits until it slows (components/fastScroll.ts).
// Each plays a clip sized to its card (components/clipSource.ts), not the wallpaper's file, but still has a decoder of its
// own: the cost grows with how many are on screen and with "Video preview quality". Guard: matrix appear:videoThumbs.
type Seen = (on: boolean) => void;
const watchers = new Map<Element, Seen>();
const off = new WeakSet<Element>(); // watched, but known to be far off screen (watchOff)
const late = new Set<Element>(); // …since a fast scroll: told once it slows
let io: IntersectionObserver | null = null;
// PERF: one observer for every card and bar item, not one each: a scroll then computes one batch of intersections. It
// stops watching while a wheel glide or a native scroll moves a list fast and watches everything again once it slows: its first report then
// tells each item where it is (components/fastScroll.ts)
function observer(): IntersectionObserver {
  if (io) return io;
  holdWhileFast({ start: () => io!.disconnect(), end: () => {
    for (const el of watchers.keys()) if (!off.has(el)) io!.observe(el);
    for (const el of late) if (off.has(el)) watchers.get(el)?.(false);
    late.clear();
  } });
  return io = new IntersectionObserver((es) => { for (const e of es) watchers.get(e.target)?.(e.isIntersecting); });
}
function observe(el: Element, cb: Seen) {
  const o = observer();
  watchers.set(el, cb);
  if (!scrollingFast() && !off.has(el)) o.observe(el);
}
// PERF: `far`: an element its list knows to be off screen (the playlist bar's, hooks/useFarItems.ts) leaves the observer,
// which would compute where it is in every frame of any scroll; it is off screen until it's near again
export function watchOff(el: Element, far: boolean) {
  if (far === off.has(el)) return;
  if (far) off.add(el); else off.delete(el);
  const cb = watchers.get(el);
  if (!cb) return;
  if (scrollingFast()) { late.add(el); return; } // a fast scroll changes no preview
  if (far) { io?.unobserve(el); cb(false); } else observer().observe(el);
}
function unobserve(el: Element) {
  watchers.delete(el);
  io?.unobserve(el);
}

// true while `want` holds and the element is on screen (the same shared observer; a Browse card's gif waits for it,
// components/Card.tsx)
export function useOnScreen(ref: RefObject<Element | null>, want: boolean): boolean {
  const [visible, setVisible] = useState(false);
  useEffect(() => {
    const el = ref.current;
    if (!want || !el) return;
    observe(el, setVisible);
    return () => { unobserve(el); setVisible(false); };
  }, [want, ref]);
  return want && visible;
}

// true from the first time `ref`'s element is on screen while `want` holds, and for good: a Browse card's gif mounts then and
// stays (components/Card.tsx). PERF: one render, when it turns; nothing watches after it (useOnScreen and a mount flag would take
// three: on screen, mounted, and the watch's reset). Guard: probe-layout perf:browseCards
export function useSeenOnce(ref: RefObject<Element | null>, want: boolean): boolean {
  const [seen, setSeen] = useState(false);
  useEffect(() => {
    const el = ref.current;
    if (seen || !want || !el) return;
    observe(el, (on) => { if (on) setSeen(true); });
    return () => unobserve(el);
  }, [seen, want, ref]);
  return seen;
}
