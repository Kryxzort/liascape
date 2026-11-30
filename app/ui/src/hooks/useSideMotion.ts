import { useEffect, useLayoutEffect, useRef, type RefObject } from "react";
import { useStore } from "../store";
import { afterLayout, closeSide, gridGlideMs, openSide, playGrid, snapGrid, type GridSnap } from "../components/sideMotion";
import { sidePlace, sideReturn, type SidePlace } from "./gridKeys";

// the open card's place, per page: outside the component, as a tab visit rebuilds Browse (and drops the kept Library's
// effects) while its sidebar stays open. Guard: probe-sidebar place:*:tabs
const places: Record<"library" | "browse", { place: SidePlace | null; moved: boolean }> = { library: { place: null, moved: false }, browse: { place: null, moved: false } };

// The item sidebar's open / close for one page (components/sideMotion.ts): the grid's FLIP and the panel's slide. `shown` is
// the page's useLinger of its focus (SidePanel's `closing`). An item switch plays nothing here (SidePanel's carousel); motion
// off nothing at all (the panel fades: index.css :root.no-motion, the cards take their new columns at once).
export function useSideMotion(kind: "library" | "browse", shown: { value: string | null; closing: boolean },
  scrollRef: RefObject<HTMLElement | null>, gridRef: RefObject<HTMLElement | null>, motion: boolean) {
  // FLIP, first half: where the cards are before the focus change renders the dock — read inside the store update, on the
  // click or key that opens or closes it (its layout is clean then), so every caller of focusLib / focusBrowse is covered
  const pending = useRef<GridSnap | null>(null);
  // whether another panel (the filter column) already docked there: then the grid keeps its room and nothing glides
  const roomBefore = useRef(0);
  useEffect(() => {
    if (!motion) return;
    const key = kind === "library" ? "libFocus" : "browseFocus";
    return useStore.subscribe((s, p) => {
      if (s[key] === p[key] || (s[key] && p[key])) return;
      pending.current = snapGrid(gridRef.current);
      roomBefore.current = scrollRef.current ? parseFloat(getComputedStyle(scrollRef.current).marginRight) || 0 : 0;
    });
  }, [kind, gridRef, scrollRef, motion]);

  // the card's place across an open and its close (hooks/gridKeys.ts sidePlace / sideReturn), motion on or off and however
  // it closes (the ×, Escape, the scrim, the filter panel taking the side, the item going): read in the store update, as the
  // FLIP's first half is. `moved`: the user scrolled the list while it was open (a wheel, the scrollbar, a paging key, a box
  // selection at its edge) or picked another card in it, so the card that shows keeps the place it has instead.
  // Guard: probe-sidebar place:*
  useEffect(() => {
    const key = kind === "library" ? "libFocus" : "browseFocus", pre = kind === "library" ? "lib-" : "br-";
    const mem = places[kind];
    // the focus moved while this page was away: what it remembers is another card's
    if (mem.place && mem.place.id !== pre + useStore.getState()[key]) mem.place = null;
    let unwatch = () => {};
    const watch = () => {
      const sc = scrollRef.current;
      unwatch();
      if (!sc) return;
      const on = () => { mem.moved = true; };
      // the scrollbar (which may never report its release), or a press beside the cards that scrolls (hooks/useMarquee.ts)
      let held = false;
      const press = (e: PointerEvent) => {
        if (e.target === sc && e.offsetX >= sc.clientWidth) on();
        else held = e.button === 0 && !(e.target as HTMLElement | null)?.closest?.(".card");
      };
      const release = () => { held = false; };
      const scroll = () => { if (held) on(); };
      // a paging key the list takes: not one a control has (a button's Space, a slider's Home / End, the sidebar's own scroll)
      const keys = (e: KeyboardEvent) => { if (["PageUp", "PageDown", "Home", "End", " "].includes(e.key)
        && !(e.target as HTMLElement | null)?.closest?.("input, textarea, select, button, a, [contenteditable], [role=slider], .side-panel")) on(); };
      sc.addEventListener("wheel", on, { passive: true });
      sc.addEventListener("pointerdown", press);
      sc.addEventListener("scroll", scroll, { passive: true });
      addEventListener("pointerup", release);
      addEventListener("pointercancel", release);
      addEventListener("keydown", keys);
      unwatch = () => {
        sc.removeEventListener("wheel", on); sc.removeEventListener("pointerdown", press); sc.removeEventListener("scroll", scroll);
        removeEventListener("pointerup", release); removeEventListener("pointercancel", release); removeEventListener("keydown", keys);
        unwatch = () => {};
      };
    };
    if (useStore.getState()[key]) watch();
    const unsub = useStore.subscribe((s, p) => {
      const now = s[key], was = p[key];
      if (now === was) return;
      if (now && !was) { mem.place = sidePlace(scrollRef.current, pre + now); mem.moved = false; watch(); return; }
      // another card picked while open: from now on the shown card keeps the place it has, even the first one picked again
      if (now && was) { mem.moved = true; return; }
      if (!now && was) { unwatch(); sideReturn(scrollRef.current, mem.place, pre + was, mem.moved); mem.place = null; }
    });
    return () => { unsub(); unwatch(); };
  }, [kind, scrollRef]);

  const last = useRef<{ id: string | null; closing: boolean }>({ id: null, closing: false });
  const docking = useRef(0);
  useLayoutEffect(() => {
    const p = last.current, id = shown.value, closing = shown.closing;
    last.current = { id, closing };
    const what = !id ? null : closing ? (p.closing ? null : "close") : !p.id || p.closing ? "open" : null;
    const snap = pending.current;
    pending.current = null;
    if (!what || !motion) return;
    const sc = scrollRef.current;
    const panel = sc?.parentElement?.querySelector<HTMLElement>(`:scope > .side-panel[data-side="${kind}"]`);
    if (!sc || !panel) return;
    clearTimeout(docking.current);
    if (what === "open") {
      // while the cards glide out from under the opening panel, the grid's scroll box reaches under it (index.css
      // [data-docking]: the same content box, so the same columns) and doesn't clip them; back to its margin once they
      // landed. Not when the filter column held that room already: the grid doesn't change (Guard: probe-filters swap:*)
      if (!roomBefore.current) {
        panel.dataset.docking = "";
        docking.current = window.setTimeout(() => { delete panel.dataset.docking; }, gridGlideMs() + 34);
      }
    }
    // PERF: everything starts in the first frame's own layout pass, not in the click's task: the first Element.animate()
    // there lays out the commit inside the input (a forced layout; Guard: probe-layout perf:sidebar). The frame paints after
    // it, so no frame shows the panel without its motion.
    afterLayout(sc, () => {
      if (what === "open") openSide(panel); else closeSide(panel);
      playGrid(snap, gridRef.current, sc);
    });
  }, [shown.value, shown.closing]); // eslint-disable-line react-hooks/exhaustive-deps
  useEffect(() => () => clearTimeout(docking.current), []);
}
