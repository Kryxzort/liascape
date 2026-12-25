import { useCallback, useSyncExternalStore, type RefObject } from "react";

// A card's hover (its lift, glow, controls and preview) as `data-hover` on the hovered .card and on its button under the
// pointer; index.css and the cards read it in place of `:hover`. It follows `:hover`, except while the grid's cards glide to
// other columns (components/sideMotion.ts playGrid): the browser moves `:hover` to whatever slides under a resting pointer,
// and nothing in CSS can hold that back.
// PERF: each card that slid under the pointer started its hover and dropped it again: a restyle, a lift, a glow and a
// containment flip on most frames of the glide, and its preview handed to the real file and back. So during a glide only a
// pointer that really moved changes the hover (the browser's own events for a still one carry the same coordinates), and the
// card under it once everything landed takes it then. The cards stay under the pointer all along (unlike .glide-fast,
// components/fastScroll.ts): a click or a right-click on a gliding card acts on it.
// Guard: probe-sidebar side:open:hover
const ATTR = "data-hover";
type Hover = { card: Element | null; button: Element | null };
let shown: Hover = { card: null, button: null };
const AWAY = -1e6;
let x = AWAY, y = AWAY; // where the pointer last really was; AWAY: out of the window
let hold: object | null = null; // the glide that holds the hover
const watchers = new Map<Element, () => void>();

const at = (t: EventTarget | null): Hover => {
  const card = t instanceof Element ? t.closest(".card") : null;
  return { card, button: card ? (t as Element).closest("button") : null };
};
// 1 px: a mouse event's coordinates are whole pixels, a pointer event's aren't
const moved = (e: MouseEvent) => Math.abs(e.clientX - x) >= 1 || Math.abs(e.clientY - y) >= 1;

function show(h: Hover) {
  const was = shown;
  shown = h;
  if (was.button !== h.button) { was.button?.removeAttribute(ATTR); h.button?.setAttribute(ATTR, ""); }
  if (was.card === h.card) return;
  was.card?.removeAttribute(ATTR); h.card?.setAttribute(ATTR, "");
  for (const c of [was.card, h.card]) if (c) watchers.get(c)?.();
}

// a hover event that only a glide caused, under a pointer at rest (components/iconMotion.ts: a gliding card's icon doesn't act)
export const glidedUnder = (e: PointerEvent) => hold !== null && !moved(e);

// the hover waits until these glides are over (finished, or cancelled by the next one, which holds it in turn)
export function holdCardHover(glides: Animation[]) {
  if (!glides.length) return;
  const mine = hold = {};
  void Promise.allSettled(glides.map((a) => a.finished)).then(() => {
    // the card under the pointer now: the browser may not have looked since a frame of the glide. In a ResizeObserver's first
    // callback, on the frame's own layout: nothing is forced (the root always has a box, so it always comes)
    const ro = new ResizeObserver(() => {
      ro.disconnect();
      if (hold !== mine) return;
      hold = null;
      show(at(document.elementFromPoint(x, y)));
    });
    ro.observe(document.documentElement);
  });
}

let installed = false;
export function installCardHover() {
  if (installed) return;
  installed = true;
  const o = { capture: true, passive: true };
  document.addEventListener("pointermove", (e) => {
    if (!moved(e) && hold) return;
    x = e.clientX; y = e.clientY;
    // the glide may have brought this card under the pointer before it moved: no boundary is crossed now
    if (hold) show(at(e.target));
  }, o);
  document.addEventListener("mouseover", (e) => {
    if (hold && !moved(e)) return;
    x = e.clientX; y = e.clientY;
    show(at(e.target));
  }, o);
  document.addEventListener("mouseout", (e) => { if (!e.relatedTarget) { x = y = AWAY; show(at(null)); } }, o);
}

const cardOf = (wrap: RefObject<Element | null>) => wrap.current?.parentElement ?? null;
const isShown = (wrap: RefObject<Element | null>) => shown.card !== null && cardOf(wrap) === shown.card;
function watch(wrap: RefObject<Element | null>, cb: () => void) {
  const card = cardOf(wrap);
  if (!card) return () => {};
  watchers.set(card, cb);
  return () => { watchers.delete(card); };
}
// `wrap`'s card is hovered (its .thumb-wrap, a direct child). PERF: only the two cards a hover leaves and enters render
export function useCardHover(wrap: RefObject<Element | null>): boolean {
  const subscribe = useCallback((cb: () => void) => watch(wrap, cb), [wrap]);
  return useSyncExternalStore(subscribe, () => isShown(wrap));
}
