import { useState } from "react";
import { CARD_STILL_W, still, type ScreenView } from "../api/client";
import { effectiveTarget, shownScreens, useStore } from "../store";

// The still of what one screen shows (a follower: All's wallpaper), filling its tile: the top bar's carousel (ScreenCarousel.tsx)
// and the arrangement (ScreenMap.tsx). A screen that shows no wallpaper (unplugged, not in use) has none
export function ScreenPicture({ s }: { s: ScreenView }) {
  const path = useStore((st) => (shownScreens(st.screens).some((x) => x.id === s.id) ? st.playingBy[effectiveTarget(st.screens, s.id)] : null) ?? null);
  const item = useStore((st) => (path ? st.libraryItems.find((i) => i.videoPath === path) : undefined));
  const from = item ? item.thumbnailPath || item.animatedThumbnailPath : null;
  const src = from ? still(from, CARD_STILL_W, item?.filesVersion) : null;
  // the picture shown and, under it, the one before it: a new one fades in over the old, which fades out where none follows.
  // PERF: nothing new is asked for or decoded while the window is inactive
  const active = useStore((st) => st.appActive);
  const [pics, setPics] = useState<{ now: string | null; was: string | null }>({ now: active ? src : null, was: null });
  if (active && src !== pics.now) setPics({ now: src, was: pics.now });
  return (
    <>
      {pics.was && <img key={pics.was} className={`screen-pic${pics.now ? "" : " gone"}`} src={pics.was} alt="" decoding="async" draggable={false} />}
      {pics.now && <img key={pics.now} className="screen-pic new" src={pics.now} alt="" decoding="async" draggable={false} />}
    </>
  );
}
