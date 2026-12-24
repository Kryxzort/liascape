// PERF: while a wheel glide or a native scroll (a touchpad, the scrollbar, the keyboard; hooks/useSmoothScroll.ts) moves a list fast, nothing in it changes but its offset, until the
// glide slows below FAST_OFF:
//   - no preview starts or stops: the cards' on-screen watchers stop watching (components/autoplay.ts, and the report of
//     what is on screen, components/previewQueue.ts), so a card that comes on screen keeps its still and one that leaves
//     keeps its <video> (off screen, unpainted); once the glide slows they watch again and what changed happens at once,
//     in one React commit;
//   - no card takes the pointer (index.css `.glide-fast`: the scroller carries the class meanwhile): the card under a
//     resting pointer neither lifts, glows nor starts its hover preview, and its buttons don't light up; a press meanwhile
//     stops the glide and does nothing else (the cards aren't under it to take it).
// Each preview <video> mounted or dropped is a compositor layer added or removed and a media element coming up over several
// frames (its metadata, its size, its first frame), and each hover state's change (a shadow's or a glyph's glow growing)
// changes the painted bounds of what it lights: every one of those frames made Chromium lay out all the page's compositor
// layers again (Layerize, ~200 on a Library of playing previews; a quarter of a fast glide's frames), the bursts of missed
// frames; and each watched card cost its observers' intersections every frame. A card a fast glide only passes would have
// shown its preview for a moment, if at all. Below FAST_ON nothing waits (a single notch's glide never does).
// Guard: probe-layout perf:glideHold, perf:glideHold:native.
const FAST_ON = 1; // px per ms: about a screen a second
const FAST_OFF = 0.5;
const fast = new Set<Element>();
type Hold = { start: () => void; end: () => void };
const holds = new Set<Hold>();

// a scroller's speed (px per ms) each frame of a glide (hooks/useSmoothScroll.ts) or every few frames of a native scroll,
// 0 when it stops, from the scroller it moves
export function scrollSpeed(el: Element, pxPerMs: number) {
  if (pxPerMs >= FAST_ON) {
    if (fast.has(el)) return;
    fast.add(el); el.classList.add("glide-fast");
    if (fast.size === 1) for (const h of [...holds]) h.start();
    return;
  }
  if (pxPerMs >= FAST_OFF || !fast.delete(el)) return;
  el.classList.remove("glide-fast");
  if (!fast.size) for (const h of [...holds]) h.end();
}

// a list scrolling fast; `el`: this one
export const scrollingFast = (el?: Element) => (el ? fast.has(el) : fast.size > 0);

// `start` when a fast glide begins, `end` when the last one slows
export function holdWhileFast(h: Hold) { holds.add(h); }
