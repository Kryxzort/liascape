import { watchNear } from "./nearScreen";

// A Browse card's picture that couldn't be had (offline for a moment: the backend asked its source twice by then) is asked
// for again on a real sign that it may come now: the PC is online again, or its card comes back into view. Never on a timer.
// A source that refuses is not flooded: after RETRIES asks that failed, a card coming into view asks no more, only the
// network's return starts anew, and two asks for one picture are ASK_GAP_MS apart.
// PERF: outside React, on the <img> itself: its src set again loads it again, so neither this card nor one at rest renders,
// and nothing is watched once every picture is in. Guard: matrix browse:lostPicture
const RETRIES = 3;
const ASK_GAP_MS = 10_000;
type Lost = { near: boolean; due: boolean; tries: number; askedAt: number; unwatch: () => void };
const lost = new Map<HTMLImageElement, Lost>();

function ask(img: HTMLImageElement, l: Lost) {
  const src = img.getAttribute("src");
  if (!src) return;
  l.due = false;
  l.tries++;
  l.askedAt = performance.now();
  img.setAttribute("src", src);
}
function onOnline() {
  for (const [img, l] of lost) {
    l.tries = 0;
    // one off screen asks when its card comes into view
    if (l.near) ask(img, l); else l.due = true;
  }
}

// `img`'s load failed, for the first time or again (`scroller`: the list its card scrolls in)
export function pictureLost(img: HTMLImageElement, scroller: string) {
  if (lost.has(img)) return;
  if (!lost.size) addEventListener("online", onOnline);
  // seen where it failed: that it is in view isn't a sign, that it comes back is
  const l: Lost = { near: true, due: false, tries: 0, askedAt: performance.now(), unwatch: () => {} };
  lost.set(img, l);
  l.unwatch = watchNear(img, scroller, (near) => {
    const back = near && !l.near;
    l.near = near;
    if (back && (l.due || (l.tries < RETRIES && performance.now() - l.askedAt >= ASK_GAP_MS))) ask(img, l);
  });
}
// it loaded, or its card is gone; true = it had been lost
export function pictureFound(img: HTMLImageElement): boolean {
  const l = lost.get(img);
  if (!l) return false;
  l.unwatch();
  lost.delete(img);
  if (!lost.size) removeEventListener("online", onOnline);
  return true;
}
