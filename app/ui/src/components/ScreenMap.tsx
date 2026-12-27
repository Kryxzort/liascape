import { useRef, useState, type KeyboardEvent, type PointerEvent } from "react";
import type { ScreenView } from "../api/client";
import { useStore } from "../store";
import { ScreenPicture } from "./ScreenPicture";
import { snap, spread, step, type Rect } from "./screenSnap";

// the map's box (index.css .screen-map) and its margin, px
const W = 352, H = 168, PAD = 8;
const MOVED_PX = 4; // a press that moves less is a click

type Drag = { id: string; x0: number; y0: number; dx: number; dy: number };

// The arrangement: every screen Liascape knows as a tile of its proportions with what it shows, where it lies. A tile dragged,
// or moved with the arrow keys while it has focus, lands flush beside another (screenSnap.ts). Only Liascape's picture of the
// layout: it orders the carousel, the compositor's own is never touched. The connected screens lie over the unplugged ones,
// which are dimmed: a screen left at another desk may have the same place. One scale fits nearly every arrangement
// of the same screens, so a move slides tiles without resizing them. Guard: probe-screens screens:map:*, lint/screen-snap.mjs
export function ScreenMap({ screens }: { screens: ScreenView[] }) {
  const patch = useStore((s) => s.patchScreen);
  const [drag, setDrag] = useState<Drag | null>(null);
  const held = useRef<Drag | null>(null);
  const move = (d: Drag | null) => { held.current = d; setDrag(d); };

  const rect = (s: ScreenView): Rect => ({ id: s.id, x: s.x, y: s.y, w: s.logicalWidth || 1920, h: s.logicalHeight || 1080 });
  const on = spread(screens.filter((s) => s.connected).map(rect)), off = screens.filter((s) => !s.connected).map(rect);
  const tiles = [...off, ...on];
  const left = Math.min(...tiles.map((t) => t.x)), top = Math.min(...tiles.map((t) => t.y));
  // room for all in a row and the two tallest on each other; only a taller pile (or gaps) is drawn smaller
  const wide = Math.max(tiles.reduce((n, t) => n + t.w, 0), Math.max(...tiles.map((t) => t.x + t.w)) - left);
  const [h1 = 0, h2 = 0] = tiles.map((t) => t.h).sort((a, b) => b - a);
  const scale = Math.min((W - 2 * PAD) / wide, (H - 2 * PAD) / Math.max(h1 + h2, Math.max(...tiles.map((t) => t.y + t.h)) - top));
  const x0 = (W - (Math.max(...tiles.map((t) => t.x + t.w)) - left) * scale) / 2 - left * scale;
  const y0 = (H - (Math.max(...tiles.map((t) => t.y + t.h)) - top) * scale) / 2 - top * scale;

  // a connected screen lies beside the connected ones; an unplugged one beside any
  const beside = (t: Rect) => (on.includes(t) ? on : tiles).filter((o) => o !== t);
  // the moved tile's place, and that of any tile drawn off its own (spread): what is saved is what is shown
  const place = (t: Rect, to: { x: number; y: number }, how: "now" | "step") => {
    for (const o of on.includes(t) ? on : [t]) {
      const p = o === t ? to : { x: o.x, y: o.y }, s = screens.find((x) => x.id === o.id)!;
      if (p.x !== s.x || p.y !== s.y) patch(o.id, p, how);
    }
  };
  const down = (e: PointerEvent<HTMLButtonElement>, t: Rect) => {
    if (e.button !== 0) return;
    e.currentTarget.setPointerCapture(e.pointerId);
    move({ id: t.id, x0: e.clientX, y0: e.clientY, dx: 0, dy: 0 });
  };
  const drop = (t: Rect) => {
    const d = held.current;
    move(null);
    if (!d || d.id !== t.id || Math.hypot(d.dx, d.dy) < MOVED_PX) return;
    place(t, snap({ ...t, x: t.x + Math.round(d.dx / scale), y: t.y + Math.round(d.dy / scale) }, beside(t)), "now");
  };
  const key = (e: KeyboardEvent, t: Rect) => {
    // a drag's Escape lets go of it where it was, the popover stays
    if (e.key === "Escape" && held.current) { e.preventDefault(); e.stopPropagation(); move(null); return; }
    if (!e.key.startsWith("Arrow")) return;
    e.preventDefault(); e.stopPropagation();
    const to = held.current ? null : step(t, beside(t), e.key);
    if (to) place(t, to, "step");
  };

  return (
    <div className="screen-map" role="group" aria-label="Arrangement of the screens">
      {tiles.map((t) => {
        const s = screens.find((x) => x.id === t.id)!, d = drag?.id === t.id ? drag : null;
        const state = !s.connected ? "unplugged" : !s.use ? "not in use" : "";
        return (
          <button key={t.id} type="button" className="screen-map-tile" data-map-tile={t.id} data-off={state || undefined} data-dragging={d ? "" : undefined}
            aria-label={`${s.name}${state ? `, ${state}` : ""}. The arrow keys move it`} title={state ? `${s.name}: ${state}` : undefined}
            style={{ width: t.w * scale, height: t.h * scale, transform: `translate(${x0 + t.x * scale + (d?.dx ?? 0)}px, ${y0 + t.y * scale + (d?.dy ?? 0)}px)` }}
            onPointerDown={(e) => down(e, t)} onKeyDown={(e) => key(e, t)}
            onPointerMove={(e) => { const h = held.current; if (h?.id === t.id) move({ ...h, dx: e.clientX - h.x0, dy: e.clientY - h.y0 }); }}
            onPointerUp={() => drop(t)} onPointerCancel={() => move(null)}>
            <ScreenPicture s={s} />
            <span className="screen-map-name">{s.name}</span>
          </button>
        );
      })}
    </div>
  );
}
