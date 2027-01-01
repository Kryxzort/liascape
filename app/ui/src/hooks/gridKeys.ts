import { shortcutsBlocked } from "./rangeDrag";

// a dialog or the screen settings are up: no key reaches the cards behind them. Guard: probe-select lib:dialogKeys
export const dialogUp = () => !!document.querySelector(".screen-pop, .modal-backdrop");

// the backdrop of the dialog on top: they share one z-index, so the last in the page covers the others
export const topDialog = () => [...document.querySelectorAll(".modal-backdrop:not([data-closing])")].at(-1) ?? null;

// Keyboard focus in the Library / Browse grids (the WE-style sidebar): ← → step one card, ↑ ↓ one row (the
// grid's `--cols`, set by useGridFit), Enter acts on the focused card, Escape closes the sidebar. The grid owns a key only
// when nothing else wants it: no dropdown / modal open, no slider held, and — for arrows and Enter — the key isn't
// aimed at a field or a button (a focused slider in the sidebar steps itself; Enter on a button presses it).
export function gridOwnsKey(e: KeyboardEvent): boolean {
  if (e.defaultPrevented || e.ctrlKey || e.metaKey || e.altKey) return false;
  if (dialogUp() || document.querySelector(".sel-pop")) return false;
  if (e.key === "Escape") return !shortcutsBlocked() || !(e.target as HTMLElement | null)?.closest?.("input, textarea");
  if (shortcutsBlocked()) return false;
  const t = e.target as HTMLElement | null;
  return !t?.closest?.("input, textarea, select, button, a, [contenteditable], .sel");
}

// the index the key moves to (clamped to the list), or null for a key that isn't a move
export function stepIndex(i: number, key: string, cols: number, n: number): number | null {
  const d = key === "ArrowRight" ? 1 : key === "ArrowLeft" ? -1 : key === "ArrowDown" ? cols : key === "ArrowUp" ? -cols : 0;
  if (!d || n === 0) return null;
  if (i < 0) return 0;
  const j = i + d;
  return j < 0 || j >= n ? i : j;
}

export const gridCols = (el: HTMLElement | null) => (el ? +getComputedStyle(el).getPropertyValue("--cols") || 1 : 1);

// the card's layout top in its scroll view (its offset parents: the grid, then the scroll box, both positioned) — not its
// drawn box: a card gliding to new columns as the sidebar opens (components/sideMotion.ts) is drawn where it was
// (index.css `.scroll` and `.grid` are position: relative); NaN when the chain misses the scroll box.
// To the fraction of a pixel: offsetTop rounds each step of the chain to a whole pixel, so a top kept through a re-fit to
// cards of another size would come back up to ~1.5 px off, past the 1 px a close may move it (probe-sidebar place:*).
// The drawn box less the card's own transforms (the glide's translate + scale, a hover lift's transform) is its layout box.
function topIn(sc: HTMLElement, c: HTMLElement) {
  let y = 0, e: HTMLElement | null = c;
  for (; e && e !== sc; e = e.offsetParent as HTMLElement | null) y += e.offsetTop;
  if (e !== sc) return NaN;
  const cs = getComputedStyle(c);
  const tr = cs.translate === "none" ? [] : cs.translate.split(" "), sc2 = cs.scale === "none" ? [] : cs.scale.split(" ");
  const ty = parseFloat(tr[1] ?? "0") || 0, sy = parseFloat(sc2[1] ?? sc2[0] ?? "1") || 1;
  const m = cs.transform === "none" ? null : new DOMMatrixReadOnly(cs.transform);
  if (m && (m.b || m.c || m.d <= 0) || sy <= 0) return y - sc.scrollTop; // a rotation or a flip: the whole-pixel chain
  const oy = parseFloat(cs.transformOrigin.split(" ")[1] ?? "0") || 0, d = m ? m.d : 1, f = m ? m.f : 0;
  // drawn top = layout top + oy + ty + sy·(f − d·oy): the transform, then scale, then translate, about the origin
  const layout = c.getBoundingClientRect().top - oy - ty - sy * (f - d * oy);
  return layout - sc.getBoundingClientRect().top - sc.clientTop;
}
// scroll the least that shows the card whole
function showWhole(sc: HTMLElement, c: HTMLElement) {
  const t = topIn(sc, c), b = t + c.offsetHeight;
  if (Number.isNaN(t)) { c.scrollIntoView({ block: "nearest" }); return; }
  if (t < 0) sc.scrollTop += t;
  else if (b > sc.clientHeight) sc.scrollTop += Math.min(t, b - sc.clientHeight);
}

// the focused card into view (nearest edge, no glide) — after the docked sidebar re-fitted the grid (two frames)
export function revealCard(morphId: string) {
  requestAnimationFrame(() => requestAnimationFrame(() => {
    const c = document.querySelector(`[data-morph-id="${CSS.escape(morphId)}"]`)?.closest<HTMLElement>(".card");
    const sc = c?.closest<HTMLElement>(".scroll");
    if (c?.offsetParent && sc) showWhole(sc, c); // (no offset parent: its page is hidden)
  }));
}

const cardOf = (morphId: string) => document.querySelector(`[data-morph-id="${CSS.escape(morphId)}"]`)?.closest<HTMLElement>(".card") ?? null;

// one keep per list: a newer one (a close's return over the open's keep, the filter panel's row over either) takes the
// scroll over from the one still running, so two never pull it apart
// how long a keep holds the card's row: about the 12 frames it polled for
const KEEP_MS = 200;
const keeping = new WeakMap<HTMLElement, () => void>();

// A card the pointer just focused (a right-click, Browse's plain click) while the sidebar was closed: the docked sidebar opens
// and the grid re-fits its columns (`useGridFit`), which moved the card — often out of view, from under the pointer.
// Keep its row's top where it was in the scroll view: first in the frame of the re-fit (a ResizeObserver delivers after
// useGridFit's, which is older, and before the sidebar's glide reads where the cards landed: components/sideMotion.ts
// afterLayout), then whenever the list's or its content's box changes within the next KEEP_MS; then make sure it's whole in view. Read from layout (offsetTop), not the drawn
// box: the card glides to its new place on `translate` meanwhile, and its drawn box would make this scroll chase the glide.
// A wheel / pointer-down in the list hands the scroll back to the user. `top`: where to hold it (its top in the scroll view)
// instead of where it is now; `whole: false` leaves it where it was held (a close puts a card back where it was, partly
// shown or not). Guard: probe-sidebar lib:reflow, place:*
export function keepCardInView(sc: HTMLElement | null, morphId: string, o: { top?: number; whole?: boolean } = {}) {
  const find = () => cardOf(morphId);
  const c0 = find();
  if (!sc || !c0) return;
  keeping.get(sc)?.();
  const top0 = o.top ?? topIn(sc, c0);
  let timer = 0, stopped = false;
  // held whenever the list's box or its content's box changes (a re-fit and what it moves), never polled: a frame's read of
  // a card's drawn box while its glide runs recomputes the page's style, and 12 of them were the open's slowest frames
  const ro = new ResizeObserver(step);
  const stop = () => { stopped = true; ro.disconnect(); clearTimeout(timer); sc.removeEventListener("wheel", stop); sc.removeEventListener("pointerdown", stop);
    if (keeping.get(sc) === stop) keeping.delete(sc); };
  keeping.set(sc, stop);
  const root = document.documentElement;
  function step(es: ResizeObserverEntry[]) {
    if (stopped) return;
    const c = find();
    if (!c) { stop(); return; }
    const d = es.some((e) => e.target !== root) ? topIn(sc!, c) - top0 : 0;
    if (Math.abs(d) > 0.5) sc!.scrollTop += d;
    if (es.some((e) => e.target === root)) { stop(); showWhole(sc!, c); } // the end (below)
  }
  // PERF: the end's look at the card comes in this observer's next callback, after that frame's layout and before its paint:
  // read in the timer, it laid a dirty page out on the spot. The root always has a box, so the callback always comes. A hidden
  // window draws no frame: it looks at once. Guard: probe-layout perf:sidebarKeep
  timer = window.setTimeout(() => {
    if (o.whole === false) { stop(); return; }
    if (!document.hidden) { ro.observe(root); return; }
    const c = find();
    stop();
    if (c) showWhole(sc, c);
  }, KEEP_MS);
  sc.addEventListener("wheel", stop, { passive: true });
  sc.addEventListener("pointerdown", stop);
  ro.observe(sc);
  for (const el of sc.children) ro.observe(el);
}

// ---- the item sidebar's place: closing puts the card back where it was before the opening ----
// Opening keeps the card's row (keepCardInView above) and then scrolls it whole into view; closing re-fits the grid to more
// columns, which alone would leave the scroll where the opening put it: with the list at its top and a card of the 2nd row
// opened (it stays the 2nd row while the dock has fewer columns), the 1st row would end scrolled out above.
// `sidePlace` reads the card's top in the scroll view at the opening (in the store update, before the dock renders: the
// layout is clean); `sideReturn`, at the close, keeps a card's top through the closed grid's first layout with the same
// keep, so the scroll is right before that frame paints and the cards' glide back (components/sideMotion.ts playGrid, whose
// observer is newer) ends there. Which card: the one opened, back to its top from before the opening — unless the list was
// scrolled while open or another card was picked in it: then the card the sidebar shows keeps the place it has now, and when
// it is out of view the list's first visible row does. Guard: probe-sidebar place:*
export type SidePlace = { id: string; top: number };
export function sidePlace(sc: HTMLElement | null, morphId: string): SidePlace | null {
  const c = cardOf(morphId);
  if (!sc || !c?.offsetParent) return null; // (no offset parent: its page is hidden)
  const top = topIn(sc, c);
  return Number.isFinite(top) ? { id: morphId, top } : null;
}
// the first card whose top shows (layout, not the drawn box: cards may still glide)
function firstShown(sc: HTMLElement): string | null {
  for (const c of sc.querySelectorAll<HTMLElement>(".grid > .card")) {
    const t = topIn(sc, c);
    if (t >= -1 && t < sc.clientHeight) return c.querySelector<HTMLElement>("[data-morph-id]")?.dataset.morphId ?? null;
  }
  return null;
}
export function sideReturn(sc: HTMLElement | null, place: SidePlace | null, shownId: string | null, moved: boolean) {
  if (!sc?.offsetParent) return;
  if (place && !moved && place.id === shownId && cardOf(place.id)) { keepCardInView(sc, place.id, { top: place.top, whole: false }); return; }
  const c = shownId ? cardOf(shownId) : null, t = c ? topIn(sc, c) : NaN;
  const id = c && t + c.offsetHeight > 0 && t < sc.clientHeight ? shownId : firstShown(sc);
  if (id) keepCardInView(sc, id, { whole: false });
}
