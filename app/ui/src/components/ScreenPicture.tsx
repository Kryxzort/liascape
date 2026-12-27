import { useState, type CSSProperties } from "react";
import { CARD_STILL_W, still, type ScreenView } from "../api/client";
import { effectiveTarget, shownScreens, useStore } from "../store";

// The still of what one screen shows (a follower: All's wallpaper), filling its tile: the top bar's carousel (ScreenCarousel.tsx)
// and the arrangement (ScreenMap.tsx). One picture across the screens is drawn across their tiles: each shows its part, fitted
// as the wallpaper is. A screen that shows no wallpaper (unplugged, not in use) has none.
// Guard: probe-screens screens:span:look
type Pic = { key: string; src: string; at?: CSSProperties };
const FIT = { fill: "cover", fit: "contain", stretch: "fill" } as Record<string, "cover" | "contain" | "fill">;
export function ScreenPicture({ s }: { s: ScreenView }) {
  const path = useStore((st) => (shownScreens(st.screens).some((x) => x.id === s.id) ? st.playingBy[effectiveTarget(st.screens, s.id)] : null) ?? null);
  const item = useStore((st) => (path ? st.libraryItems.find((i) => i.videoPath === path) : undefined));
  const from = item ? item.thumbnailPath || item.animatedThumbnailPath : null;
  const src = from ? still(from, CARD_STILL_W, item?.filesVersion) : null;
  const fit = useStore((st) => (s.part ? st.screens?.spanFit ?? (st.settings?.videoScale as string | undefined) ?? "fill" : null));
  // the picture laid over the whole canvas, of which the tile shows its own part
  const place = (): CSSProperties | undefined => {
    if (!s.part || !fit) return undefined;
    const [x, y, w, h, cw, ch] = s.part, pc = (n: number, of: number) => `${(n / of) * 100}%`;
    return { inset: "auto", left: pc(-x, w), top: pc(-y, h), width: pc(cw, w), height: pc(ch, h), objectFit: FIT[fit] };
  };
  const key = src && (s.part ? `${src} ${s.part.join()} ${fit}` : src);
  // the picture shown (its place too) and, under it, the one before it: a new one fades in over the old, which fades out where none follows.
  // PERF: nothing new is asked for or decoded while the window is inactive
  const active = useStore((st) => st.appActive);
  const [pics, setPics] = useState<{ now: Pic | null; was: Pic | null }>(() => ({ now: active && src && key ? { key, src, at: place() } : null, was: null }));
  if (active && key !== (pics.now?.key ?? null)) setPics({ now: src && key ? { key, src, at: place() } : null, was: pics.now });
  return (
    <>
      {pics.was && <img key={pics.was.key} className={`screen-pic${pics.now ? "" : " gone"}`} style={pics.was.at} src={pics.was.src} alt="" decoding="async" draggable={false} />}
      {pics.now && <img key={pics.now.key} className="screen-pic new" style={pics.now.at} src={pics.now.src} alt="" decoding="async" draggable={false} />}
    </>
  );
}
