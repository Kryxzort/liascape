import { useCallback, useSyncExternalStore, type RefObject } from "react";
import { holdWhileFast, scrollingFast } from "./fastScroll";

// A card's hover (its lift, glow, controls and preview) as `data-hover` on the hovered .card and on its button under the
// pointer; index.css and the cards read it in place of `:hover`. It follows `:hover`, except while the grid's cards glide to
// other columns (components/sideMotion.ts playGrid): the browser moves `:hover` to whatever slides under a resting pointer,
// and nothing in CSS can hold that back.
// PERF: each card that slid under the pointer started its hover and dropped it again: a restyle, a lift, a glow and a
// containment flip on most frames of the glide, and its preview handed to the real file and back. So during a glide only a
// pointer that really moved changes the hover (the browser's own events for a still one carry the same coordinates), and the
// card under it once everything landed takes it then. The cards stay under the pointer all along (unlike .glide-fast,
// components/fastScroll.ts): a click or a right-click on a gliding card acts on it.
// While a list scrolls fast its cards don't take the pointer (components/fastScroll.ts): the look leaves the hovered card at
// once, its preview (`previewed`, what useCardHover tells) goes back only once the list slows. Handing it back mounts a
// <video> and drops one up to 0.3 s later, by then off screen, in the middle of the glide.
// A press that began off the cards (a selection box, hooks/useMarquee.ts) hovers none it is dragged over until it is released:
// the box's first move often reaches a card, and its preview was mounted under the box only to be dropped at once, leaving the
// page's layout dirty right where the box reads the cards' places.
// Guard: probe-sidebar side:open:hover, probe-layout perf:glideHold, perf:glideHold:native, probe-select perf:drag, lib:pressHover
const ATTR = "data-hover";
type Hover = { card: Element | null; button: Element | null };
let shown: Hover = { card: null, button: null };
const AWAY = -1e6;
let x = AWAY, y = AWAY; // where the pointer last really was; AWAY: out of the window
let hold: object | null = null; // the glide that holds the hover
let pressedOff = false; // the main button is held from a press off the cards
const watchers = new Map<Element, () => void>();
let previewed: Element | null = null; // the card whose preview is the hovered one

const at = (t: EventTarget | null): Hover => {
  const card = t instanceof Element && !pressedOff ? t.closest(".card") : null;
  return { card, button: card ? (t as Element).closest("button") : null };
};
// 1 px: a mouse event's coordinates are whole pixels, a pointer event's aren't
const moved = (e: MouseEvent) => Math.abs(e.clientX - x) >= 1 || Math.abs(e.clientY - y) >= 1;

function show(h: Hover) {
  const was = shown;
  shown = h;
  if (was.button !== h.button) { was.button?.removeAttribute(ATTR); h.button?.setAttribute(ATTR, ""); }
  if (was.card !== h.card) { was.card?.removeAttribute(ATTR); h.card?.setAttribute(ATTR, ""); }
  if (!scrollingFast()) preview();
}
function preview() {
  const was = previewed;
  if (was === shown.card) return;
  previewed = shown.card;
  for (const c of [was, previewed]) if (c) watchers.get(c)?.();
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
  holdWhileFast({ start: () => {}, end: preview });
  const o = { capture: true, passive: true };
  document.addEventListener("pointerdown", (e) => { pressedOff = e.button === 0 && e.pointerType === "mouse" && !(e.target as Element).closest?.(".card"); }, o);
  // the card it was released on takes the hover: the pointer crosses no boundary now
  document.addEventListener("pointerup", (e) => { if (pressedOff && !(e.buttons & 1)) { pressedOff = false; if (!hold) show(at(e.target)); } }, o);
  document.addEventListener("pointermove", (e) => {
    if (!moved(e) && hold) return;
    x = e.clientX; y = e.clientY;
    // the glide may have brought this card under the pointer before it moved: no boundary is crossed now
    if (hold) show(at(e.target));
  }, o);
  document.addEventListener("mouseover", (e) => {
    if (!(e.buttons & 1)) pressedOff = false; // its release never came here (a native drag, another window)
    if (hold && !moved(e)) return;
    x = e.clientX; y = e.clientY;
    show(at(e.target));
  }, o);
  document.addEventListener("mouseout", (e) => { if (!e.relatedTarget) { x = y = AWAY; show(at(null)); } }, o);
}

const cardOf = (wrap: RefObject<Element | null>) => wrap.current?.parentElement ?? null;
const isShown = (wrap: RefObject<Element | null>) => previewed !== null && cardOf(wrap) === previewed;
function watch(wrap: RefObject<Element | null>, cb: () => void) {
  const card = cardOf(wrap);
  if (!card) return () => {};
  watchers.set(card, cb);
  return () => { watchers.delete(card); };
}
// `wrap`'s card shows its hovered preview (its .thumb-wrap, a direct child). PERF: only the two cards a hover leaves and enters render
export function useCardHover(wrap: RefObject<Element | null>): boolean {
  const subscribe = useCallback((cb: () => void) => watch(wrap, cb), [wrap]);
  return useSyncExternalStore(subscribe, () => isShown(wrap));
}
