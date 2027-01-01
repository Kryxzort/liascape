import { memo, useEffect, useRef, useState } from "react";
import { Check, X } from "lucide-react";
import { thumb, anim, cardStill, type Wallpaper } from "../api/client";
import { failKeyOf, useStore } from "../store";
import { CardFailed } from "./FailedNote";
import { DownloadStep } from "./DownloadStep";
import { actionBlocked, isWorkshopItem, subscribeIsDownload } from "./subscribeMode";
import { TypeIcon } from "./TypeIcon";
import { useNearScreen } from "./nearScreen";
import { pictureFound, pictureLost } from "./pictureRetry";
import { useSeenOnce } from "./autoplay";
import { useCardHover } from "./cardHover";

// USER-RULED: Browse card mirrors the Library card — the card IS the thumbnail with a 2-line centered
// title overlay. Interactions (docs/decisions.md § "Left click does the tab's main action, right click opens the item
// sidebar"): click / right-click → focus (the item sidebar shows it, components/ItemSide.tsx); Ctrl /
// Shift-click → select only; double-click → download & apply; the hover download button (bottom-right, where the Library
// card's trash sits) → download & apply; middle-click → open the source page/location.
// COOL: animated preview is a *layered* element kept mounted (opacity-toggled), not a src swap.
export const Card = memo(function Card({
  w, playing, selected, focused, inLibrary, progress, gifOnHover, gifIdle, badge, badgeOn = false, onClick, onContext, onMiddle, onCancel, onDownload,
}: {
  w: Wallpaper; playing: boolean; selected: boolean; focused: boolean; inLibrary: boolean; progress: number | undefined;
  // Settings → "On hover" / "Not hovered" reach the gif before the still image (Browse.tsx)
  gifOnHover: boolean; gifIdle: boolean;
  // the source it came from (Browse.tsx sourceName), shown while the grid merges more than one (`badgeOn`): kept mounted, so
  // it fades in and out with the view instead of popping
  badge?: string; badgeOn?: boolean;
  onClick: (e: React.MouseEvent, w: Wallpaper) => void;
  onContext: (w: Wallpaper) => void; onMiddle: (w: Wallpaper) => void; onCancel: (w: Wallpaper) => void; onDownload: (w: Wallpaper) => void;
}) {
  const wrapRef = useRef<HTMLDivElement>(null);
  const hover = useCardHover(wrapRef);
  const sub = useStore((s) => subscribeIsDownload(s.settings)) && isWorkshopItem(w);
  // a download the mode can't do now (components/subscribeMode.ts actionBlocked): the button dimmed, its tooltip says why. PERF:
  // a string per card, the same for every card of a list
  const getOff = useStore((s) => isWorkshopItem(w) ? actionBlocked(s.settings, s.steam, "download") : null);
  const active = !!w.animatedThumbnailUrl && (hover ? gifOnHover : gifIdle);
  // PERF: the gif asks for its file only once the still is in (loaded or failed). Both come from the backend's media
  // origin, whose 6 browser connections every picture of the page waits in line for, and the still's request already
  // downloads the gif the backend makes both from (ServerHost RemotePreview): asked together, a card's two requests hold two
  // connections for one download, and every card's gif (mounted at once, not lazily like the still) queued ahead of the
  // stills on screen. The gif is the still's overlay anyway: nothing shows sooner without it. Guard: matrix
  // browse:gifAfterStill, scripts/test-card-pictures.sh
  const [stillIn, setStillIn] = useState(false);
  const stillRef = useRef<HTMLImageElement>(null);
  // PERF: the still is asked for only while the card is near the grid's view (components/nearScreen.ts: on screen or within
  // half a screen of it), not at Chromium's lazy-loading distance, and a still not in when its card leaves that band is
  // dropped (its src removed aborts the request, as at unmount below): the stills far below the screen, and those of cards a
  // fast scroll only passed, held the media origin's connections ahead of the cards on screen. A still that is in stays.
  // Guard: matrix browse:nearStills
  // (once the still is in, where the card is changes nothing: it stops watching, so a scroll doesn't render it again.
  // Guard: probe-layout perf:browseCards)
  const near = useNearScreen(stillRef, ".br-scroll", !stillIn);
  const askStill = near || stillIn;
  useEffect(() => { const i = stillRef.current; if (askStill && i?.getAttribute("src") && i.complete) setStillIn(true); }, [askStill]);
  // keep the gif mounted once activated → re-hover never restarts it (just unhides the live frame). PERF: and only once its
  // card is on screen: every gif of a card whose still came in, asked at once, queued ahead of the stills on screen.
  // Guard: matrix browse:nearStills; one render when it mounts: probe-layout perf:browseCards
  const mounted = useSeenOnce(stillRef, active && stillIn);
  // A remote workshop preview's STATIC thumbnail is the
  // gif's frame-0, which is often pure black (fade-in loops). So a gif not playing / the gif's loop-gap
  // showed black. For remote animated items use /still (first non-black/white frame); local items
  // already ship a real extracted thumbnail (api/client.ts cardStill).
  const staticSrc = cardStill(w) ?? thumb(w.thumbnailUrl);
  const gifSrc = w.animatedThumbnailUrl ? anim(w.animatedThumbnailUrl) : null;
  const downloading = progress !== undefined;
  const dlStatus = useStore((s) => s.downloadStatus[w.pageUrl]); // PERF: this card's own slice
  // what couldn't be done with it (its last download, subscribe, unsubscribe…): over the picture with a Retry
  const failKey = failKeyOf(w);
  const failed = useStore((s) => s.downloadFailed[failKey]);
  // PERF: a removed <img> keeps loading (Chromium holds it alive until it's done); dropping its src aborts the request, so a
  // dropped list's thumbnails stop holding the backend's connections (store reload). Guard: matrix browse:switchSource.
  useEffect(() => {
    const wrap = wrapRef.current;
    return () => { for (const i of wrap?.querySelectorAll("img") ?? []) { pictureFound(i); if (!i.complete) i.removeAttribute("src"); } };
  }, []);
  return (
    <div className={`card lib${playing ? " playing" : ""}${selected ? " selected" : ""}${focused ? " focused" : ""}`} data-key={w.pageUrl}>
      <div className="thumb-wrap" ref={wrapRef} data-morph-id={`br-${w.pageUrl}`}
        onClick={(e) => onClick(e, w)}
        onDoubleClick={(e) => { if (!e.ctrlKey && !e.metaKey && !e.shiftKey) onDownload(w); }}
        onContextMenu={(e) => { e.preventDefault(); onContext(w); }}
        onMouseDown={(e) => { if (e.button === 1) e.preventDefault(); }} // stop middle-click autoscroll
        onAuxClick={(e) => { if (e.button === 1) { e.preventDefault(); onMiddle(w); } }}
       >
        <img ref={stillRef} className="thumb" src={askStill ? staticSrc : undefined} loading="lazy" decoding="async" alt=""
          onLoad={(e) => { pictureFound(e.currentTarget); setStillIn(true); }} onError={(e) => { pictureLost(e.currentTarget, ".br-scroll"); setStillIn(true); }} />
        {gifSrc && mounted && (
          // backgroundImage = the static frame → the gif's loop-gap shows the thumbnail, not black flicker
          <img className="thumb anim" src={gifSrc} decoding="async" alt=""
            onLoad={(e) => pictureFound(e.currentTarget)} onError={(e) => pictureLost(e.currentTarget, ".br-scroll")}
            style={{ opacity: active ? 1 : 0, backgroundImage: `url("${staticSrc}")`, backgroundSize: "cover", backgroundPosition: "center" }} />
        )}
        {/* its type's icon, top-left, as on the Library's card. Guard: probe-filters filter:type:icon */}
        <TypeIcon scene={w.isScene} preset={w.isPreset} />
        {/* already downloaded (the library holds it — Browse.tsx libraryKeys); top-right, the type icon's opposite corner */}
        {inLibrary && !failed && <span className="badge inlib ico" data-in-library><Check size={11} strokeWidth={3} />In library</span>}
        {/* the source it came from, while the grid merges several: the In library chip's look, under it in the same corner (the
            bottom is the title's and the download button's); a failure over the picture hides it too. Guard: probe-filters src:merge */}
        {badge && <span className={`badge src${badgeOn && !failed ? "" : " off"}`} data-src-badge={badge} aria-hidden={!badgeOn || !!failed || undefined}>{badge}</span>}
        {/* hover download button (bottom-right, the Library card's trash spot): a solid accent arrow on a dark round chip (index.css
            `.dl-btn` — a hollow outline gets lost on bright thumbnails). A click on the card opens the sidebar. */}
        {/* not on a card the library already has: it would only apply the library's copy — double-click / Enter / the sidebar's Apply do that */}
        {!downloading && !inLibrary && !failed && (
          <button className="dl-btn" title={getOff ?? (sub ? "Subscribe & apply" : "Download & apply")} data-dl-sub={sub || undefined}
            aria-disabled={getOff ? true : undefined}
            onClick={(e) => { e.stopPropagation(); if (!getOff) onDownload(w); }} onDoubleClick={(e) => e.stopPropagation()}>
            {/* two parts, so the arrow can drop into its tray on hover (components/iconMotion.ts). The arrow + tray span y 2.6–21.1
                (strokes included): the viewBox is shifted so THEIR centre is the box centre, not the paths' grid's. Subscribe
                (components/subscribeMode.ts) draws the sidebar's cloud-download the same way: the cloud is the tray, the
                arrow drops out of it. Guard: probe-steam look:dlCentre, steam:subMerge:labels, probe-sidebar look:dlHover */}
            <svg className="dl-glyph" viewBox="0 -0.15 24 24" fill="none" aria-hidden>
              <path className="dl-arrow" d={sub ? "M15.3 16.4h-2.2V11h-2.2v5.4H8.7l3.3 4.3z" : "M19 9h-4V3H9v6H5l7 7 7-7z"}
                stroke="currentColor" strokeWidth="0.85" strokeLinejoin="round" strokeLinecap="round" />
              <path className="dl-tray" d={sub ? "M4.393 15.269A7 7 0 1 1 15.71 8h1.79a4.5 4.5 0 0 1 2.436 8.284" : "M3.5 15.5v2.5a2 2 0 0 0 2 2h13a2 2 0 0 0 2-2v-2.5"}
                fill="none" stroke="currentColor" strokeWidth="2.2" strokeLinejoin="round" strokeLinecap="round" />
            </svg>
          </button>
        )}
        {downloading && (
          <div className="dl-overlay">
            <span className="dl-label" data-dl-label>{progress! > 0 ? `${Math.round(progress! * 100)}%` : <DownloadStep status={dlStatus} short />}</span>
            {/* no percent → an indeterminate sweep, so a long wait never looks frozen */}
            <div className={`dl-bar${progress! > 0 ? "" : " indet"}`}><div className="dl-fill" style={progress! > 0 ? { width: `${Math.round(progress! * 100)}%` } : undefined} /></div>
            <button className="dl-x" aria-label="Cancel the download" onClick={(e) => { e.stopPropagation(); onCancel(w); }}><X size={14} /></button>
          </div>
        )}
        <CardFailed failKey={failKey} text={(!downloading && failed) || null} />
        {/* bottom title bar, 2-line clamp, centered white (same as Library) */}
        <div className="lib-title" data-title={w.title}><span>{w.title}</span></div>
      </div>
      {/* the hover's shadow and glow, faded on opacity (index.css .card-glow); last, so the thumbnail stays the first child */}
      <span className="card-glow" aria-hidden="true" />
      {/* the focused card's own, faded the same way (.card-focus-glow) */}
      <span className="card-focus-glow" aria-hidden="true" />
    </div>
  );
});
