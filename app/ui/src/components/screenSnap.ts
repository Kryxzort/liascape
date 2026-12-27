// Where a screen's tile may lie in the arrangement (components/ScreenMap.tsx), in the desktop's logical pixels (a scaled screen counts as
// large as it is there): flush against
// another tile's side, their tops, middles or bottoms (their left edges, centres or right edges above and below) in line, and
// over none. Pure: checked without a page by `npm run lint` (lint/screen-snap.mjs); in the app probe-screens screens:map:*.
export type Rect = { id: string; x: number; y: number; w: number; h: number };
type At = { x: number; y: number };

const overlap = (a: Rect, b: Rect) => a.x < b.x + b.w && b.x < a.x + a.w && a.y < b.y + b.h && b.y < a.y + a.h;

// every place `t` may take beside `others`
function places(t: Rect, others: Rect[]): At[] {
  const out: At[] = [];
  for (const o of others) {
    const xs = [o.x, o.x + Math.round((o.w - t.w) / 2), o.x + o.w - t.w], ys = [o.y, o.y + Math.round((o.h - t.h) / 2), o.y + o.h - t.h];
    for (const x of [o.x + o.w, o.x - t.w]) for (const y of ys) out.push({ x, y });
    for (const y of [o.y + o.h, o.y - t.h]) for (const x of xs) out.push({ x, y });
  }
  return out.filter((p) => !others.some((o) => overlap({ ...t, ...p }, o)));
}

const nearest = (ps: At[], cost: (p: At) => number): At | null => {
  let best: At | null = null, least = Infinity;
  for (const p of ps) { const c = cost(p); if (c < least) { least = c; best = p; } }
  return best;
};

// a tile let go at `t`: the nearest place
export const snap = (t: Rect, others: Rect[]): At =>
  nearest(places(t, others), (p) => Math.hypot(p.x - t.x, p.y - t.y)) ?? { x: t.x, y: t.y };

// an arrow key: the next place that way, one straight along it before one to the side; null when there is none
export function step(t: Rect, others: Rect[], key: string): At | null {
  const dir = key === "ArrowLeft" ? [-1, 0] : key === "ArrowRight" ? [1, 0] : key === "ArrowUp" ? [0, -1] : key === "ArrowDown" ? [0, 1] : null;
  if (!dir) return null;
  const along = (p: At) => (p.x - t.x) * dir[0] + (p.y - t.y) * dir[1], aside = (p: At) => Math.abs((p.x - t.x) * dir[1]) + Math.abs((p.y - t.y) * dir[0]);
  return nearest(places(t, others).filter((p) => along(p) > 0), (p) => along(p) + 4 * aside(p));
}

// The tiles as they can be drawn: one over an earlier one (a compositor that tells no positions puts every screen at 0,0; a
// screen came back with another size or scale) moves off it, right or down, whichever way it lay.
export function spread(tiles: Rect[]): Rect[] {
  const out: Rect[] = [];
  for (const t of [...tiles].sort((a, b) => a.x - b.x || a.y - b.y)) {
    const r = { ...t };
    for (let o = out.find((x) => overlap(r, x)); o; o = out.find((x) => overlap(r, x))) {
      const dx = t.x - o.x, dy = t.y - o.y;
      if (dy > 0 && dy > Math.abs(dx)) r.y = o.y + o.h; else r.x = o.x + o.w;
    }
    out.push(r);
  }
  return tiles.map((t) => out.find((x) => x.id === t.id)!);
}
