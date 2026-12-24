import { useSyncExternalStore } from "react";

// The top bar never wraps from 761 px up (index.css § narrow windows): below these widths its controls fold to their icons,
// the label moving into the aria-label and a tooltip — the sort first (SORT_NARROW), then the labelled buttons (Import, Undo,
// Stop) and the screen carousel's name (BUTTONS_NARROW), the search field last (SEARCH_NARROW, components/TopbarSearch.tsx);
// index.css closes the bar's gaps and paddings up in between (1019.98 px) and once more with the search. Each width is what the
// fullest bar needs above it, the screen carousel included, plus a margin for font metrics: Browse with Undo, Stop, Go to
// selected, the search field at its 120 px minimum, the source strip at its 110 px and the Workshop's split; the Library with
// Undo, Stop, Go to playing and Import; Settings with Undo, Stop and the level switch. The app logo stands at the bar's left end
// down to 800 px (components/Logo.tsx). The same widths as index.css's media queries.
// STATUS_NARROW: the playlist bar's background work says its count alone (components/BarStatus.tsx)
// Guard: probe-filters split:noWrap:*, search:fold, search:worst:*, probe-logo logo:topbar:*, probe-screens screens:car:room:*
export const SORT_NARROW = "(max-width: 1359.98px)";
export const BUTTONS_NARROW = "(max-width: 1199.98px)";
export const STATUS_NARROW = "(max-width: 999.98px)";
export const SEARCH_NARROW = "(max-width: 879.98px)";
type Tier = typeof SORT_NARROW | typeof BUTTONS_NARROW | typeof STATUS_NARROW | typeof SEARCH_NARROW;
const sub = (q: string) => (cb: () => void) => { const m = matchMedia(q); m.addEventListener("change", cb); return () => m.removeEventListener("change", cb); };
const subs = { [SORT_NARROW]: sub(SORT_NARROW), [BUTTONS_NARROW]: sub(BUTTONS_NARROW), [STATUS_NARROW]: sub(STATUS_NARROW), [SEARCH_NARROW]: sub(SEARCH_NARROW) };
export const useNarrow = (q: Tier) => useSyncExternalStore(subs[q], () => matchMedia(q).matches);
