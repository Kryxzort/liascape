import type { TrashItem, TrashPlaylist } from "../api/client";

// What the library's trash holds, as Settings counts it and TrashDialog.tsx lists it: wallpapers and saved playlists in one list,
// the newest delete first.
export type TrashEntry = ({ kind: "wallpaper"; key: string; title: string } & TrashItemRest) | ({ kind: "playlist"; key: string; title: string } & TrashPlaylist);
type TrashItemRest = Omit<TrashItem, "key" | "title"> & { folder: string };

export const itemKey = (i: { batch: string; source: string; key: string }) => `${i.batch}/${i.source}/${i.key}`;

export const trashEntries = ({ items, playlists }: { items: TrashItem[]; playlists: TrashPlaylist[] }): TrashEntry[] => [
  ...items.map(({ key, ...i }): TrashEntry => ({ ...i, kind: "wallpaper", folder: key, key: itemKey({ ...i, key }) })),
  ...playlists.map((p): TrashEntry => ({ ...p, kind: "playlist", key: p.batch, title: p.name })),
].sort((a, b) => Date.parse(b.deletedAt) - Date.parse(a.deletedAt));

export const plural = (n: number, what: string) => `${n} ${what}${n === 1 ? "" : "s"}`;
// "2 wallpapers and 1 playlist"; a kind there is none of isn't named
export const countOf = (wallpapers: number, playlists: number) =>
  [wallpapers && plural(wallpapers, "wallpaper"), playlists && plural(playlists, "playlist")].filter(Boolean).join(" and ");
export const trashCount = (all: { kind: TrashEntry["kind"] }[]) => {
  const lists = all.filter((e) => e.kind === "playlist").length;
  return countOf(all.length - lists, lists);
};
