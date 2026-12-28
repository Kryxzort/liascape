import { useEffect, type RefObject } from "react";
import { watchOff } from "../components/autoplay";

// PERF: the playlist bar's items more than a view away from the row's own view are marked `data-far`: skipped for good
// (index.css `.pl-item[data-far]`, content-visibility: hidden) and out of the on-screen watch (components/autoplay.ts).
// `content-visibility: auto` alone skips their contents too, but Chromium then asks where each of them is, three times in
// every frame of whatever scrolls: with a long playlist the Library's glide paid for ~300 items nobody could see.
// Which are far is arithmetic (the items are one width), done when the row scrolls, resizes or its items change. The view's
// neighbours stay `auto`, so a wheel, a drag at the row's edge or a scrollbar finds the next items ready. While the
// keyboard tabs none is skipped for good (index.css): Tab still reaches every item's button.
// Guard: probe-layout perf:barFar, perf:barFarGlide
const marks = new WeakMap<Element, () => void>();

// after a jump written in an animation frame: its scroll event comes only a frame later, and the items it lands on would be
// painted empty until then
export const markFar = (row: Element) => marks.get(row)?.();

// `items`: the shown list; a change of it (added, removed, reordered) marks them again
export function useFarItems(rowRef: RefObject<HTMLElement | null>, items: readonly string[]) {
  useEffect(() => {
    const row = rowRef.current;
    if (!row?.firstElementChild) return;
    let view = 0, pitch = 0, lo = -1, hi = -1;
    const mark = () => {
      if (!view || !pitch) return; // folded, or not laid out yet: as it was
      const x = row.scrollLeft, a = Math.floor((x - view) / pitch), b = Math.ceil((x + 2 * view) / pitch);
      if (a === lo && b === hi) return;
      lo = a; hi = b;
      const els = row.children as HTMLCollectionOf<HTMLElement>;
      for (let i = 0; i < els.length; i++) {
        const el = els[i], far = i < a || i > b;
        if (far !== (el.dataset.far != null)) { if (far) el.dataset.far = ""; else delete el.dataset.far; }
        watchOff(el, far);
      }
    };
    // sizes come from the observer's callback, after the frame's layout and before its paint: nothing is measured in an
    // effect. The first item too: its width follows the Thumbnail shape
    const ro = new ResizeObserver(() => {
      view = row.clientWidth;
      const first = row.firstElementChild as HTMLElement | null;
      pitch = first?.offsetWidth ? first.offsetWidth + (parseFloat(getComputedStyle(row).columnGap) || 0) : 0;
      lo = hi = -1;
      mark();
    });
    ro.observe(row); ro.observe(row.firstElementChild);
    row.addEventListener("scroll", mark, { passive: true });
    marks.set(row, mark);
    return () => {
      ro.disconnect(); row.removeEventListener("scroll", mark);
      if (marks.get(row) === mark) marks.delete(row);
    };
  }, [rowRef, items]);
}
