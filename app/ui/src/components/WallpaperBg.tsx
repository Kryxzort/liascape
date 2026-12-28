import { useEffect, useMemo, useRef, useState, type SyntheticEvent } from "react";
import { effectiveTarget, useStore } from "../store";
import { media, api } from "../api/client";

// LIVE wallpaper played behind the UI (position:fixed, z-index 0). The playing video if it's a video;
// when the wallpaper changes to a SCENE (no playable video) keep the last shown; nothing ever played →
// a random library video. Synced to the live mpv position, PAUSED when backgrounded (appActive) or while the
// wallpaper itself is paused (store.wallpaperPaused: WS pause-changed, and /current on every poll; Guard: probe-matrix
// pause:appBg), and
// re-synced the instant it refocuses. A wallpaper change SWAPS the src in place (no crossfade) — same
// as the desktop, which swaps instantly (mpv `loadfile` in timed/advance modes, or a restart in others).
// A video that left the library (trash, unsubscribe, delete) is never shown again, playing or last played, and one whose
// file is gone (its <video> errors) is skipped at once: the next one takes over in place, a random library video, else
// nothing (dark). Guard: probe-settings bg:removed, bg:fileGone
export function WallpaperBg() {
  const playingPath = useStore((s) => s.playingPath);
  const libraryItems = useStore((s) => s.libraryItems);
  const appActive = useStore((s) => s.appActive);
  const paused = useStore((s) => s.wallpaperPaused);
  const videoScale = useStore((s) => (s.settings?.videoScale as string) ?? "fill");
  const globalSpeed = useStore((s) => (s.settings?.speed as number) ?? 1);

  const vids = useMemo(() => libraryItems.filter((i) => !i.isScene && isVid(i.videoPath)).map((i) => i.videoPath), [libraryItems]);
  const fvOf = useMemo(() => new Map(libraryItems.map((i) => [i.videoPath, i.filesVersion])), [libraryItems]);
  // the videos that were in the library and left it — adjusted during render, so no frame shows one. Only a departure
  // counts: a video the library never listed (a one-off play, the library not loaded yet) still shows.
  const [seen, setSeen] = useState<{ vids: string[]; gone: ReadonlySet<string> }>({ vids, gone: new Set() });
  let gone = seen.gone;
  if (seen.vids !== vids) {
    const now = new Set(vids);
    const g = new Set([...seen.gone].filter((p) => !now.has(p)));
    for (const p of seen.vids) if (!now.has(p)) g.add(p);
    gone = g;
    setSeen({ vids, gone: g });
  }
  // the sources whose <video> errored (the file is gone), by URL: the same path with new files (a redownload) is tried again
  const [broken, setBroken] = useState<ReadonlySet<string>>(() => new Set());
  const urlOf = (p: string) => media(p, fvOf.get(p));
  const usable = (p: string | null): p is string => !!p && !gone.has(p) && !broken.has(urlOf(p));

  const playingVideo = playingPath && isVid(playingPath) && usable(playingPath) ? playingPath : null;
  // the last video that played (kept while a scene plays) — adjusted during render, so no frame shows the old one
  const [lastPlayed, setLastPlayed] = useState<string | null>(playingVideo);
  if (playingVideo && playingVideo !== lastPlayed) setLastPlayed(playingVideo);
  const lastOk = usable(lastPlayed) ? lastPlayed : null;
  // nothing (left) to show → one random library video, kept while it's still in the library and plays (a download or a
  // delete elsewhere must not swap the background). The randomness is drawn once, at mount.
  const [seed] = useState(randomSeed);
  const pool = vids.filter(usable);
  const [decor, setDecor] = useState<string | null>(null);
  if (!lastOk && pool.length && (decor == null || !pool.includes(decor))) setDecor(pool[Math.floor(seed * pool.length)]);
  const bgPath = playingVideo ?? lastOk ?? (decor != null && pool.includes(decor) ? decor : null);
  const bgVideo = bgPath ? urlOf(bgPath) : null;
  // only the source on screen now: an error from one already swapped away is old news
  const onError = (e: SyntheticEvent<HTMLVideoElement>) => {
    if (bgVideo && e.currentTarget.getAttribute("src") === bgVideo) setBroken((b) => new Set(b).add(bgVideo));
  };
  const fit = videoScale === "fill" ? "cover" : "contain";

  const ref = useRef<HTMLVideoElement>(null);
  const syncLive = !!playingVideo && bgPath === playingVideo;
  // mirror the playing wallpaper's SPEED (effective = per-item override ?? global) so a 2× wallpaper's
  // bg doesn't crawl at 1× and stutter on each position-resync. Decorative (stale/random) bg → 1×.
  const place = useStore((s) => effectiveTarget(s.screens, s.selected));
  const playingItem = useMemo(() => libraryItems.find((i) => i.videoPath === playingPath), [libraryItems, playingPath]);
  const effSpeed = syncLive ? (playingItem?.screens?.[place]?.speed ?? playingItem?.speedOverride ?? globalSpeed) : 1;
  // seek the preview to the live mpv position (only meaningful when the preview IS the playing video)
  // every poll also re-reads the pause: a switch's resume (or one from another client) has no event of its own.
  // One read at a time, and a sync asked meanwhile runs once it answered (its answer may predate a pause): while the
  // backend is slow to answer (a busy player, a stalled disk) a 2 s poll would stack up more /current reads than the
  // browser's 6 connections to the API, and every other call of the page (Settings' own code, /player-engine, a save)
  // would queue behind them. Guard: probe-settings bg:onePoll
  const asking = useRef<"idle" | "busy" | "again">("idle");
  const [resync, setResync] = useState(0);
  const syncNow = () => {
    const v = ref.current;
    if (!v || !appActive) return;
    if (asking.current !== "idle") { asking.current = "again"; return; }
    asking.current = "busy";
    api.current().finally(() => { const again = asking.current === "again"; asking.current = "idle"; if (again) setResync((n) => n + 1); }).then((c) => {
      useStore.getState().setWallpaperPaused(!!c.paused);
      const vv = ref.current;
      if (!vv || !syncLive || c.path !== playingVideo || c.position == null || !vv.duration) return;
      const target = c.position % vv.duration;
      if (Math.abs(vv.currentTime - target) > 0.3) vv.currentTime = target;
    }).catch(() => {});
  };
  useEffect(() => { if (resync) syncNow(); }, [resync]); // eslint-disable-line
  useEffect(() => {
    if (!bgVideo || !appActive) return;
    const id = setInterval(syncNow, 2000);
    return () => clearInterval(id);
  }, [syncLive, playingVideo, appActive, bgVideo]); // eslint-disable-line
  // pause when backgrounded; on REFOCUS resume AND re-sync immediately. The paused preview fell behind
  // the live mpv position while away — seek right away, and AGAIN once it's actually playing (the first
  // seek can land before the just-resumed video is ready), so it snaps in-sync without the 1-2s wait.
  useEffect(() => {
    const v = ref.current;
    if (!v) return;
    if (!appActive) { v.pause(); return; }
    if (paused) { v.pause(); syncNow(); return; } // holds the wallpaper's frame (the seek lands on its paused position)
    v.play().catch(() => {});
    syncNow();
    const onPlaying = () => { syncNow(); v.removeEventListener("playing", onPlaying); };
    v.addEventListener("playing", onPlaying);
    return () => v.removeEventListener("playing", onPlaying);
  }, [appActive, bgVideo, paused]); // eslint-disable-line

  // keep playbackRate in lockstep with the live speed (override or global change applies instantly,
  // no reload) — and re-assert after a src swap, which can reset the rate to 1.
  useEffect(() => { const v = ref.current; if (v) v.playbackRate = effSpeed; }, [effSpeed, bgVideo]);

  // single persistent element — changing `src` swaps the video in place (instant), the [bgVideo] effect
  // above re-plays + re-syncs on the swap. No key/remount, no crossfade.
  if (!bgVideo) return null;
  return <video ref={ref} className="settings-bg" style={{ objectFit: fit }}
    src={bgVideo} autoPlay={!paused} muted loop playsInline onLoadedMetadata={syncNow} onError={onError} />;
}

const isVid = (p: string) => /\.(mp4|webm|mov|mkv|avi)$/i.test(p);
const randomSeed = () => Math.random();
