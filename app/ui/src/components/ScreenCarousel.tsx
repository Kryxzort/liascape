import { useEffect, useRef, useState } from "react";
import { ChevronLeft, ChevronRight } from "lucide-react";
import { CARD_STILL_W, still, type ScreenView } from "../api/client";
import { effectiveTarget, usedScreens, useStore } from "../store";
import { BUTTONS_NARROW, useNarrow } from "../hooks/useTopbarCompact";
import { FADE_EXIT_MS, useMotion } from "./motion";

// how long a face that was turned away stays to slide out (index.css .screen-car-face.out: .22 s)
const OUT_MS = 240;
// a touchpad's small wheel deltas, summed, make one step here; a mouse notch (≥ 50 px) is one step by itself
const STEP_PX = 60;

type Face = { key: string; dir: number };

// The top bar's screen carousel (multi-monitor): which screen a Library click applies to and whose wallpaper the playing ring
// marks (store `selected`). Entries: each connected screen in use, in Liascape's arrangement order, then All; one screen is a
// calm "now playing" chip alone (no arrows, dots or All). The arrows, the wheel over it and ArrowLeft / ArrowRight while it
// has focus step one entry, wrapping at the ends; dots under the chip say where the selection is. A step slides the chip's
// face 12 px the step's way as it cross-fades (motion off: the cross-fade alone). The preview is the playing item's still
// (the cards' own address, so from the browser's cache); All shows each screen's tile side by side in its proportions.
// Guard: probe-screens screens:car:*
export function ScreenCarousel() {
  const screens = useStore((s) => s.screens);
  const selected = useStore((s) => s.selected);
  const select = useStore((s) => s.select);
  const motion = useMotion();
  const narrow = useNarrow(BUTTONS_NARROW);
  const used = usedScreens(screens);
  const entries = used.length > 1 ? [...used.map((x) => x.id), "all"] : used.map((x) => x.id);
  const idx = Math.max(0, entries.indexOf(selected));
  const at = entries[idx];

  // the face shown and the ones sliding out, each with the way its step went (+1 next, −1 previous)
  const [face, setFace] = useState<Face | null>(at ? { key: at, dir: 0 } : null);
  const [gone, setGone] = useState<Face[]>([]);
  if (at && face?.key !== at) {
    // the way it went, from where the two sit (at least three entries once there is a step: a wrap is told from a long way back)
    const from = face ? entries.indexOf(face.key) : -1;
    const dir = from >= 0 && (idx - from + entries.length) % entries.length > entries.length / 2 ? -1 : 1;
    if (face) setGone((g) => [...g.filter((x) => x.key !== at && x.key !== face.key), { key: face.key, dir }]);
    setFace({ key: at, dir });
  }
  useEffect(() => {
    if (!gone.length) return;
    const t = setTimeout(() => setGone([]), motion ? OUT_MS : FADE_EXIT_MS);
    return () => clearTimeout(t);
  }, [gone, motion]);

  const acc = useRef(0);
  if (!at || !screens) return null;
  const many = entries.length > 1;
  const step = (d: number) => { if (!many) return; select(entries[(idx + d + entries.length) % entries.length]); };
  const onWheel = (e: React.WheelEvent) => {
    const d = Math.abs(e.deltaY) >= Math.abs(e.deltaX) ? e.deltaY : e.deltaX;
    if (Math.abs(d) >= 50 && e.deltaMode === 0) { acc.current = 0; step(Math.sign(d)); return; }
    acc.current += e.deltaMode === 0 ? d : Math.sign(d) * STEP_PX;
    if (Math.abs(acc.current) >= STEP_PX) { const s = Math.sign(acc.current); acc.current = 0; step(s); }
  };
  // its own keys, before the grid's: gridOwnsKey already leaves a key on a button alone
  const onKey = (e: React.KeyboardEvent) => {
    if (!many || (e.key !== "ArrowLeft" && e.key !== "ArrowRight")) return;
    e.preventDefault(); e.stopPropagation();
    step(e.key === "ArrowRight" ? 1 : -1);
  };
  const nameOf = (key: string) => key === "all" ? "All screens" : used.find((x) => x.id === key)?.name ?? "";
  const follows = (key: string) => key === "all"
    ? used.map((x) => `${x.name} ${x.follows ? "follows All" : "has its own"}`).join(" · ") : undefined;
  const name = nameOf(at);

  return (
    <div className={`screen-car${many ? "" : " single"}`} role="group" aria-label="Screen" data-screen-car={entries.length} onWheel={onWheel} onKeyDown={onKey}>
      {many && <button className="mini ico screen-car-arrow" aria-label="Previous screen" onClick={() => step(-1)}><ChevronLeft size={16} className="car-prev" /></button>}
      {/* the chip is named for the screen's settings, which open from it (docs/TODO.md: the per-screen popover) */}
      <button className="screen-car-chip" data-screen-selected={at} aria-label={`${name} settings`}
        title={narrow ? [name, follows(at)].filter(Boolean).join(": ") : follows(at)}>
        <span className="screen-car-faces">
          {gone.filter((g) => g.key !== at).map((g) => <FaceView key={`out:${g.key}`} id={g.key} dir={g.dir} out name={nameOf(g.key)} used={used} />)}
          {face && <FaceView key={`in:${face.key}`} id={face.key} dir={face.dir} name={name} used={used} />}
        </span>
        {many && <span className="screen-car-dots" aria-hidden>{entries.map((k) => <i key={k} data-on={k === at || undefined} />)}</span>}
      </button>
      {many && <button className="mini ico screen-car-arrow" aria-label="Next screen" onClick={() => step(1)}><ChevronRight size={16} className="car-next" /></button>}
    </div>
  );
}

function FaceView({ id, dir, out, name, used }: { id: string; dir: number; out?: boolean; name: string; used: ScreenView[] }) {
  const tiles = id === "all" ? used : used.filter((x) => x.id === id);
  // side by side in the arrangement's proportions: a smaller screen is a smaller tile, never so small its picture is lost
  const tall = Math.max(1, ...tiles.map((x) => x.height));
  return (
    <span className={`screen-car-face${out ? " out" : ""}`} data-face={id} style={{ "--dir": dir } as React.CSSProperties} aria-hidden={out || undefined}>
      <span className="screen-car-pv">{tiles.map((x) => <Tile key={x.id} s={x} h={x.height > 0 ? Math.max(0.55, x.height / tall) : 1} />)}</span>
      <span className="screen-car-name">{name}</span>
    </span>
  );
}

// one screen's tile in the preview: its proportions, and the still of what it shows (a follower: All's wallpaper)
function Tile({ s, h }: { s: ScreenView; h: number }) {
  const path = useStore((st) => st.playingBy[effectiveTarget(st.screens, s.id)] ?? null);
  const item = useStore((st) => (path ? st.libraryItems.find((i) => i.videoPath === path) : undefined));
  const from = item ? item.thumbnailPath || item.animatedThumbnailPath : null;
  const src = from ? still(from, CARD_STILL_W, item?.filesVersion) : null;
  // the picture shown and, under it, the one before it: a new one fades in over the old. PERF: nothing new is asked for or
  // decoded while the window is inactive
  const active = useStore((st) => st.appActive);
  const [pics, setPics] = useState<{ now: string | null; was: string | null }>({ now: active ? src : null, was: null });
  if (active && src !== pics.now) setPics({ now: src, was: pics.now });
  const ar = s.width > 0 && s.height > 0 ? s.width / s.height : 16 / 9;
  return (
    <span className="screen-car-tile" data-tile={s.id} style={{ aspectRatio: String(ar), height: `${Math.round(h * 100)}%` }}>
      {pics.was && <img key={pics.was} src={pics.was} alt="" decoding="async" />}
      {pics.now && <img key={pics.now} src={pics.now} alt="" decoding="async" className="new" />}
    </span>
  );
}
