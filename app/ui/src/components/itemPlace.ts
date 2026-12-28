import type { LibraryItem, ScreensView } from "../api/client";
import { effectiveTarget, usedScreens } from "../store";

// A wallpaper's own volume and speed where it is set per screen (LibraryItem.screens; the backend's LibMeta.At). A place is
// "all" (the screens following All share one picture, so one value) or the id of a screen with its own wallpaper; null = it
// is the same everywhere. Guard: probe-screens screens:item:*

// `away`: it isn't here now, and why
export type PlaceOption = { value: string; label: string; away?: string };
type Field = "volume" | "speed";
// whose value a place shows when it has none of its own
type From = "wallpaper" | "screen" | "global";

const NOTHING = { volume: null, speed: null, props: false };

// The places the sidebar's picker offers: All while a screen follows it (or the wallpaper has values for it), each screen with
// its own wallpaper, and a screen not here now that it has values for. In the carousel's order and names.
export function placesOf(item: LibraryItem, v: ScreensView | null): PlaceOption[] {
  const used = usedScreens(v), has = item.screens ?? {};
  const away = v?.screens.filter((s) => !used.includes(s) && has[s.id]) ?? [];
  return [
    ...(used.some((s) => s.follows) || has.all ? [{ value: "all", label: "All screens" }] : []),
    ...used.filter((s) => !s.follows).map((s) => ({ value: s.id, label: s.name })),
    ...away.map((s) => ({ value: s.id, label: s.name, away: s.connected ? "You don't use it now" : "Not connected now" })),
  ];
}

// the place the sidebar edits: the one picked in it, else what the carousel's selection shows
export function placeShown(picked: string | null, options: PlaceOption[], v: ScreensView | null, selected: string): string {
  const at = effectiveTarget(v, selected), has = (id: string | null) => options.some((o) => o.value === id);
  return picked != null && has(picked) ? picked : has(at) ? at : options[0]?.value ?? "all";
}

// `under`: what it would have there without its own
export function valueAt(item: LibraryItem | null, place: string | null, v: ScreensView | null, field: Field, global: number): { value: number; own: boolean; under: number; from: From } {
  const everywhere = item?.[field === "volume" ? "volumeOverride" : "speedOverride"] ?? null;
  if (place == null) return { value: everywhere ?? global, own: everywhere != null, under: global, from: "global" };
  const s = place === "all" ? null : v?.screens.find((x) => x.id === place && !x.follows);
  const screens = s?.[field] ?? null, own = item?.screens?.[place]?.[field] ?? null;
  const under = everywhere ?? screens ?? global;
  return { value: own ?? under, own: own != null, under, from: everywhere != null ? "wallpaper" : screens != null ? "screen" : "global" };
}

// what the library's copy says once `value` is saved, as the backend saves it: a place's value equal to `under`, what it would
// have there anyway, is none. No place: it is the value everywhere, so no place keeps one.
export function savedAt(item: LibraryItem, place: string | null, field: Field, value: number | null, under: number): Partial<LibraryItem> {
  const kept = value === under ? null : value, screens = { ...item.screens };
  const put = (id: string, n: number | null) => {
    const now = { ...NOTHING, ...screens[id], [field]: n };
    if (now.volume == null && now.speed == null && !now.props) delete screens[id]; else screens[id] = now;
  };
  if (place != null) { put(place, kept); return { screens }; }
  for (const id of Object.keys(screens)) put(id, null);
  return { ...(field === "volume" ? { volumeOverride: kept } : { speedOverride: kept }), ...(item.screens ? { screens } : {}) };
}
// the same for a place's scene properties
export function propsAt(item: LibraryItem, place: string, any: boolean): Partial<LibraryItem> {
  const screens = { ...item.screens }, now = { ...NOTHING, ...screens[place], props: any };
  if (now.volume == null && now.speed == null && !any) delete screens[place]; else screens[place] = now;
  return { screens };
}
