import { memo, useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import { createPortal } from "react-dom";
import {
  DndContext, DragOverlay, closestCenter, PointerSensor, useSensor, useSensors,
  type DragEndEvent, type DragStartEvent,
} from "@dnd-kit/core";
import { SortableContext, horizontalListSortingStrategy, useSortable } from "@dnd-kit/sortable";
import { CSS } from "@dnd-kit/utilities";
import {
  ChevronDown, SlidersHorizontal, Save, Play, X, LoaderCircle,
} from "lucide-react";
import { FolderFlap } from "./icons";
import { LocateButton } from "./LocateButton";
import { BarStatus } from "./BarStatus";
import { BarTarget } from "./BarTarget";
import { magnetRef } from "./magnet";
import { barPlaying, effectiveTarget, useStore } from "../store";
import { type LibraryItem } from "../api/client";
import { SavePlaylistModal } from "./SavePlaylistModal";
import { LoadPlaylistModal } from "./LoadPlaylistModal";
import { PlaylistSettingsModal } from "./PlaylistSettingsModal";
import { MotionThumb } from "./MotionThumb";
import { usePreviewKinds } from "./mediaAssets";
import { useOnScreen } from "./autoplay";
import { useTravelToPlaying, glideTo } from "../hooks/travelToPlaying";
import { useSmoothScroll } from "../hooks/useSmoothScroll";
import { useDockLift, dockOwnsFrame } from "../hooks/useDockLift";
import { useFarItems } from "../hooks/useFarItems";
import { useBarFold } from "../hooks/useBarFold";
import { useMotion } from "./motion";
import { usePresence } from "../hooks/usePresence";
import { revealCard } from "../hooks/gridKeys";
import { Tip } from "./Tip";
import { EaseNumber } from "./EaseNumber";

// The hovered item is the ROW's state (the hover must survive the gaps between playlist items):
// entering an item hovers it, the 10 px gaps between items keep the last one, and leaving the row (or the empty space past
// its ends) clears it. A CSS :hover drops in every gap, so the dock lift would sink and re-rise crossing from item to item.
// PERF: it lives outside PlaylistBar's React state — a hover change re-renders only the item it leaves and the one it
// enters, not the bar (its DndContext, modals and every item's props). Each item holds its own `hover` state, set from
// the same event handlers as before (same render timing). Guard: probe-plbar bar:sweepCost.
type Hover = { get: () => string | null; set: (p: string | null) => void; item: (path: string, on: (v: boolean) => void) => () => void };
function hoverStore(): Hover {
  let cur: string | null = null;
  const items = new Map<string, (v: boolean) => void>();
  return {
    get: () => cur,
    set(p) {
      if (p === cur) return;
      if (cur !== null) items.get(cur)?.(false);
      cur = p;
      if (p !== null) items.get(p)?.(true);
    },
    item(path, on) {
      items.set(path, on); on(cur === path);
      return () => { if (items.get(path) === on) items.delete(path); };
    },
  };
}
const PlItem = memo(function PlItem({ path, item: inLibrary, index, playing, hv }:
  { path: string; item?: LibraryItem; index: number; playing: boolean; hv: Hover }) {
  // a deleted wallpaper's tile keeps its picture and title while it leaves, its library item gone already.
  // Guard: probe-hidden bar:leaving
  const [last, setLast] = useState(inLibrary);
  if (inLibrary && inLibrary !== last) setLast(inLibrary);
  const item = inLibrary ?? last;
  const [hover, setHoverOn] = useState(() => hv.get() === path);
  useEffect(() => hv.item(path, setHoverOn), [hv, path]);
  const { attributes, listeners, setNodeRef, transform, transition, isDragging } = useSortable({ id: path });
  const removeFromPlaylist = useStore((s) => s.removeFromPlaylist);
  const playFrom = useStore((s) => s.playFrom);
  const focusLib = useStore((s) => s.focusLib);
  const glows = useStore((s) => s.settings?.glows !== false); // Settings → "Glow effects": off = no hover-glow layer
  // COOL: the hover glow can't escape the x-scrolling row (overflow clips it vertically). Render it as
  // a position:fixed layer portal'd to <body> at the item's box → it floats OVER the playlist bar chrome with
  // zero row padding. While hovered a rAF loop writes the item's box straight into the glow's style — a transform, so it
  // sits at the same sub-pixel position as the lifting item (left/top would snap to whole pixels and shimmer against it),
  // and no React render per frame. The first write happens before paint (layout effect): no frame at 0,0.
  // While the dock animates, the box is read only in its "dockframe" signal (after its writes; hooks/useDockLift.ts
  // dockOwnsFrame): the loop's own read would land before or after them and force a recalc / layout per frame.
  const boxRef = useRef<HTMLDivElement | null>(null);
  const glowRef = useRef<HTMLDivElement | null>(null);
  useLayoutEffect(() => {
    if (!hover) return;
    let raf = 0, last = "", lastG: HTMLDivElement | null = null;
    const write = () => {
      const el = boxRef.current, g = glowRef.current;
      if (!el || !g) return;
      const r = el.getBoundingClientRect(), k = `${r.left},${r.top},${r.width},${r.height}`;
      if (k === last && g === lastG) return; // a glow mounted later (glows / drag toggled) gets its first write too
      last = k; lastG = g;
      g.style.transform = `translate3d(${r.left}px, ${r.top}px, 0)`;
      g.style.width = `${r.width}px`; g.style.height = `${r.height}px`;
    };
    // the dock magnification moves the item in ITS rAF callback — which may run after this one in a frame: it signals each
    // frame it wrote, so the glow re-reads the box in that same frame (never a frame behind the growing item)
    const row = boxRef.current?.parentElement;
    const tick = (t: number) => { if (!dockOwnsFrame(row, t)) write(); raf = requestAnimationFrame(tick); };
    write();
    raf = requestAnimationFrame(tick);
    row?.addEventListener("dockframe", write);
    return () => { cancelAnimationFrame(raf); row?.removeEventListener("dockframe", write); };
  }, [hover]);
  const onEnter = () => hv.set(path);
  // what it shows hovered and not (Settings → "On hover" / "Not hovered"; nothing plays by itself while the window is
  // inactive, mediaAssets.ts useIdleOrder); unhovered showing its video, in view it plays a clip of it (components/autoplay.ts)
  const { hoverKind, idleKind } = usePreviewKinds(item);
  const autoVideo = useOnScreen(boxRef, !isDragging && idleKind === "video");
  // while dragging, the visible copy is the DragOverlay (portal'd above all UI); hide the in-place
  // source but keep it mounted so the sortable still reserves its gap.
  const style = { transform: CSS.Transform.toString(transform), transition, opacity: isDragging ? 0 : 1 };
  return (
    <div ref={(n) => { boxRef.current = n; setNodeRef(n); }} style={style} className={`pl-item${playing ? " playing" : ""}${hover ? " hov" : ""}`} data-key={path} data-morph-id={`pl-${path}`} data-title={item?.title}
      aria-label={item?.title} // a far item's own title is skipped (hooks/useFarItems.ts)
      {...attributes} {...listeners} onClick={() => playFrom(index)}
      onMouseEnter={onEnter}
      // right-click = the item's Library sidebar, the grid's card scrolled into view; nothing plays (docs/decisions.md § "Left
      // click does the tab's main action, right click opens the item sidebar" — the sidebar has the playlist toggle, Open in
      // file manager, Delete)
      onContextMenu={(e) => { e.preventDefault(); focusLib(path); revealCard(`lib-${path}`); }}>
      {item && <MotionThumb item={item} hover={hover} hoverKind={hoverKind} idleKind={idleKind} autoVideo={autoVideo} />}
      {/* #99000000 title bar, 10px white ellipsis */}
      <div className="pl-title">{item?.title ?? ""}</div>
      <button className="pl-remove" aria-label="Remove from playlist"
        // the hover goes with it: no glow or remove button rides its exit (hooks/usePresence.ts)
        onClick={(e) => { e.stopPropagation(); hv.set(null); removeFromPlaylist(path); }}><X size={21} /></button>
      {hover && glows && !playing && !isDragging && createPortal(<div className="pl-hover-glow" ref={glowRef} />, document.body)}
    </div>
  );
});

// The thing shown floating under the cursor while dragging — rendered in a DragOverlay portal'd to
// <body>, so it sits ABOVE all UI (not clipped by the playlist bar's overflow / backdrop-filter containing block).
function PlItemOverlay({ item }: { item?: LibraryItem }) {
  return (
    <div className="pl-item dragging" style={{ cursor: "grabbing", boxShadow: "0 12px 28px rgba(0,0,0,.5)", transform: "scale(1.05)" }}>
      {item && <MotionThumb item={item} hover={false} hoverKind="image" idleKind="image" />}
      <div className="pl-title">{item?.title ?? ""}</div>
    </div>
  );
}

// The bar's Play. The press shows at once: "Starting" with a spinner until the wallpaper is on screen (store startPlay), both
// faces in one grid cell (.xfade) so nothing beside it moves. PERF: its own component reading its own slice: the state's
// two changes per Play re-render this button, not the bar and its items. Guard: probe-plbar bar:playPress, bar:playResume
const PlayButton = memo(function PlayButton({ disabled }: { disabled: boolean }) {
  const play = useStore((s) => s.playPlaylist);
  // only where it was pressed: another screen's bar has a Play of its own
  const starting = useStore((s) => s.playStarting && (s.playStartingOn === s.selected || s.playStartingOn === effectiveTarget(s.screens, s.selected)));
  return (
    <button className={`play-btn ico${starting ? " starting" : ""}`} ref={magnetRef} onClick={() => play()} disabled={disabled}
      aria-busy={starting || undefined}>
      <span className="xfade">
        <span data-off={starting ? "" : undefined} aria-hidden={starting}><Play size={15} /> Play</span>
        <span data-off={starting ? undefined : ""} aria-hidden={!starting}><LoaderCircle size={15} className="side-sub-spin" /> Starting</span>
      </span>
    </button>
  );
});

// --playlist-bar-h on :root: the library scroll's bottom margin (index.css .lib-scroll)
let barH = -1;
function setBarH(h: number) {
  if (h === barH) return;
  barH = h;
  document.documentElement.style.setProperty("--playlist-bar-h", `${h}px`);
}

// PERF: one options object for the bar's life: useSensor memoizes on it, and a fresh literal per render changed DndContext's
// activators, re-rendering every item (each useSortable reads that context) on any render of the bar — a fold, a setting,
// a modal opening. Guard: probe-layout perf:plFold
const SENSOR_OPTS = { activationConstraint: { distance: 6 } };
const keyOfPath = (p: string) => p;
// What a screen reader says after an item's title (dnd-kit points every item's aria-describedby at this one hidden text): how
// to remove it. An item's own name is its title alone, as a far one's contents are skipped (hooks/useFarItems.ts), its
// button's words with them; one text for the bar costs nothing per item. dnd-kit's own words tell of dragging by the
// keyboard, which the bar doesn't have. Guard: probe-plbar bar:says
const A11Y = { screenReaderInstructions: { draggable: "Remove from playlist: press Tab to reach this wallpaper's remove button, then Enter." } };

export function PlaylistBar() {
  const playlist = useStore((s) => s.playlist);
  const items = useStore((s) => s.libraryItems);
  const barOf = useStore((s) => s.barOf);
  const playingPath = useStore(barPlaying);
  const reorder = useStore((s) => s.reorderPlaylist);
  const pickLib = useStore((s) => s.pickLib);
  const ps = useStore((s) => s.playlistSettings);
  const setPS = useStore((s) => s.setPlaylistSettings);
  const names = useStore((s) => s.playlistNames);
  const saveAs = useStore((s) => s.savePlaylistAs);
  const loadNamed = useStore((s) => s.loadNamedPlaylist);
  const deleteNamed = useStore((s) => s.deletePlaylist);
  const renameNamed = useStore((s) => s.renamePlaylist);
  const collapsed = useStore((s) => !!(s.settings?.isPlaylistBarCollapsed));
  const autoAdd = useStore((s) => !!(s.settings?.autoAddLibraryToPlaylist));
  const setSetting = useStore((s) => s.setSetting);

  const [showSettings, setShowSettings] = useState(false);
  const [showSave, setShowSave] = useState(false);
  const [showLoad, setShowLoad] = useState(false);
  const [dragId, setDragId] = useState<string | null>(null); // the item currently picked up (→ DragOverlay)
  // another screen's bar took this one's place (its screen unplugged, a Play from another window): what was open on the old
  // one closes, or a value still being typed or an item still held would land in the new one
  const [openOn, setOpenOn] = useState(barOf);
  if (openOn !== barOf) { setOpenOn(barOf); setShowSettings(false); setShowSave(false); setShowLoad(false); setDragId(null); }
  const byPath = useMemo(() => Object.fromEntries(items.map((i) => [i.videoPath, i])), [items]);
  const sensors = useSensors(useSensor(PointerSensor, SENSOR_OPTS));
  const rowRef = useRef<HTMLDivElement>(null);
  // the row exists while the playlist has items (it loads after the first render; folding only hides it): re-attach the
  // wheel listener whenever it (re)mounts — attached once at mount, the bar never scrolls
  const rowShown = playlist.length > 0;
  const rowSmooth = useSmoothScroll(rowRef, "x");
  const [hv] = useState(hoverStore);
  const motion = useMotion();
  // an item removed (its ×, the card's toggle, a delete) leaves in motion and its neighbours close the gap; one added or brought
  // back by Undo grows in (hooks/usePresence.ts). Guard: probe-presence bar:remove
  const { list: shown, leaving } = usePresence(playlist, keyOfPath, rowRef, motion, "self");
  useFarItems(rowRef, shown);
  const indexOf = useMemo(() => new Map(playlist.map((p, i) => [p, i])), [playlist]);
  // the dock magnification follows the pointer's x (hooks/useDockLift.ts); the hovered item (above) only drives the glow,
  // the remove button and the preview (with motion off, the glow alone: nothing lifts)
  useDockLift(rowRef, motion, !!dragId, [rowShown, playlist.length]);
  // the pointer on the row itself (not on an item): inside the run of items = a gap (keep), past either end = off them
  // …and above the items' strip (the row reaches up into the head for the magnified items' headroom) = off them too
  const onRowMove = (e: React.MouseEvent<HTMLDivElement>) => {
    const row = e.currentTarget;
    if (e.target !== row || !hv.get()) return;
    const first = row.firstElementChild?.getBoundingClientRect(), last = row.lastElementChild?.getBoundingClientRect();
    const top = row.getBoundingClientRect().top + (parseFloat(getComputedStyle(row).paddingTop) || 0);
    if (!first || !last || e.clientX < first.left || e.clientX > last.right || e.clientY < top) hv.set(null);
  };
  // …and the playlist bar's playing item (horizontal; once per session for each screen's bar)
  useTravelToPlaying(rowRef, `playlistBar:${barOf}`, "x", ".pl-item.playing", playingPath, !!playingPath && playlist.includes(playingPath));
  // expose the playlist bar's live height as --playlist-bar-h so the library scroll can pad its bottom enough to
  // reveal the last row above the bar — whether it's collapsed or expanded.
  // PERF: from the observer's own size (its first callback lands after the frame's layout, before its paint), written only
  // when it changed and kept while the bar is away (only the library page, shown with the bar, reads it): reading
  // offsetHeight at mount forced a layout inside the tab switch, and each write on :root restyles the whole page.
  // A bar leaving the page reports a 0 height before its observer is disconnected (an unmount's passive cleanup runs after
  // that frame's observations): it is never written — written, the next Library visit writes the real height back: two
  // whole-page restyles and a grid re-fit (--cols) through the wrong height. Guard: probe-layout perf:tabs.
  const playlistBarRef = useRef<HTMLDivElement>(null);
  // the fold's slide keeps the bar's layout height folded while it plays, so this writes the folded height at a collapse's
  // click and the unfolded one when an expand lands (hooks/useBarFold.ts)
  const bodyRef = useRef<HTMLDivElement>(null);
  useBarFold(playlistBarRef, bodyRef, collapsed, motion);
  useEffect(() => {
    const el = playlistBarRef.current;
    if (!el) return;
    const ro = new ResizeObserver(([e]) => { const h = Math.round(e.borderBoxSize[0].blockSize); if (h > 0) setBarH(h); });
    ro.observe(el);
    return () => ro.disconnect();
  }, []);

  const onDragStart = (e: DragStartEvent) => setDragId(String(e.active.id));
  const onDragEnd = (e: DragEndEvent) => {
    const held = dragId; setDragId(null);
    // FIX: after a pointer drop dnd-kit leaves focus on the (now-reordered) item → a stray :focus-visible
    // outline lands on the wrong card until the mouse moves. Blur it so the outline clears immediately.
    (document.activeElement as HTMLElement | null)?.blur?.();
    const { active, over } = e;
    if (held && over && active.id !== over.id) {
      const from = playlist.indexOf(String(active.id)), to = playlist.indexOf(String(over.id));
      if (from >= 0 && to >= 0) reorder(from, to);
    }
  };
  const onDragCancel = () => { setDragId(null); (document.activeElement as HTMLElement | null)?.blur?.(); };

  return (
    <div className={`playlist-bar${collapsed ? " folded" : ""}`} ref={playlistBarRef}>
      <div className="playlist-bar-head">
        {/* one chevron, turned −90° while folded (a disclosure rotates, never swaps) */}
        <button className={`mini pl-fold${collapsed ? " folded" : ""}`} aria-label={collapsed ? "Expand" : "Collapse"} aria-expanded={!collapsed}
          onClick={() => { hv.set(null); setSetting("isPlaylistBarCollapsed", !collapsed); }}><ChevronDown size={16} className="pl-chev" /></button>
        <span className="playlist-bar-label">PLAYLIST</span>
        <BarTarget />
        <EaseNumber className="playlist-bar-count" value={playlist.length} />
        <button className="mini ico" title="Playlist settings" onClick={() => setShowSettings(true)}><SlidersHorizontal size={15} /></button>
        <button className="mini ico" title="Save playlist" onClick={() => setShowSave(true)}><Save size={15} /></button>
        <button className="mini ico" title="Load playlist" onClick={() => setShowLoad(true)}><FolderFlap size={15} /></button>
        {/* "Go to playing": glides the row to the playing item, rings it, and selects its card with the sidebar open (store
            pickLib: a click's selection, without the apply; the grid shows the card, as the item's right-click does); only
            when it's in the playlist */}
        <LocateButton target="bar" className="ico" size={15} label="Go to the playing wallpaper" disabled={collapsed || !playingPath || !playlist.includes(playingPath)}
          title={playingPath && playlist.includes(playingPath) ? "Show the playing wallpaper in the playlist" : "The playing wallpaper isn't in the playlist"}
          onClick={() => { if (playingPath && glideTo(rowRef.current, ".pl-item.playing", "x", motion)) { pickLib(playingPath); revealCard(`lib-${playingPath}`); } }} />
        {/* the room between the buttons and Play: the playlist's one-time tip at its start, the Library's status line filling the
            rest up to Play (in the row: nothing moves when either comes or goes). Guard: --probe probe-firstrun.js tip:playlists,
            probe-libops bar:status:room */}
        <div className="spacer pl-tip-slot">
          <Tip id="playlists" inline when={playlist.length > 0 && !collapsed}>Play goes through these in turn. Drag one to move it, and the sliders set how long each plays.</Tip>
          <BarStatus />
        </div>
        <PlayButton disabled={playlist.length === 0} />
      </div>

      {/* PERF: kept mounted while folded (index.css hides it once the fold has played, hooks/useBarFold.ts): a click
          neither tears down nor builds the items. Guard: probe-layout perf:plFold */}
      <div className="pl-body" ref={bodyRef}>{shown.length === 0 ? (
        <div className="playlist-bar-empty" data-empty="playlist">Your playlist is empty. Tick the square on library cards to add them, and Play goes through them in turn.</div>
      ) : (
        <DndContext sensors={sensors} collisionDetection={closestCenter} accessibility={A11Y}
          onDragStart={onDragStart} onDragEnd={onDragEnd} onDragCancel={onDragCancel}>
          <SortableContext items={playlist} strategy={horizontalListSortingStrategy}>
            <div className="playlist-bar-row" ref={rowSmooth} onMouseMove={onRowMove} onMouseLeave={() => hv.set(null)}>
              {shown.map((p) => <PlItem key={p} path={p} item={byPath[p]} index={leaving(p) ? -1 : indexOf.get(p) ?? -1} playing={p === playingPath} hv={hv} />)}
            </div>
          </SortableContext>
          {/* DragOverlay portal'd to <body> → the picked-up item floats ABOVE all UI (the playlist bar's
              overflow + backdrop-filter would otherwise clip an in-place transform) */}
          {createPortal(<DragOverlay>{dragId ? <PlItemOverlay item={byPath[dragId]} /> : null}</DragOverlay>, document.body)}
        </DndContext>
      )}</div>

      {/* portal'd to body so the playlist bar's backdrop-filter containing block doesn't pin them off-screen */}
      {createPortal(<>
        <PlaylistSettingsModal open={showSettings} ps={ps} setPS={setPS}
          autoAdd={autoAdd} setAutoAdd={(v) => setSetting("autoAddLibraryToPlaylist", v)} onClose={() => setShowSettings(false)} />
        <SavePlaylistModal open={showSave} names={names} onSave={saveAs} onClose={() => setShowSave(false)} />
        <LoadPlaylistModal open={showLoad} names={names} onLoad={loadNamed} onDelete={deleteNamed} onRename={renameNamed} onClose={() => setShowLoad(false)} />
      </>, document.body)}
    </div>
  );
}
