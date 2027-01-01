import { Activity, memo, useCallback, useDeferredValue, useEffect, useState, lazy, Suspense } from "react";
import { LEVELS, LEVEL_LABEL, levelOf } from "./settingsLevel";
import { LayoutGroup } from "framer-motion";
import { RefreshCw, Square, Undo2 } from "lucide-react";
import { glideTo } from "./hooks/travelToPlaying";
import { useStableFn } from "./hooks/useStableFn";
import { useSteamAppPresence } from "./hooks/useSteamAppPresence";
import { anyPlaying, useStore, usedScreens } from "./store";
import { Notice } from "./components/Notice";
import { ScreenCarousel } from "./components/ScreenCarousel";
import { useShallow } from "zustand/react/shallow";
import { eventsOpened, useEvents, type LiascapeEvent } from "./api/events";
import { readImportFailures, setImportFailures } from "./store/importFailures";
import { Browse } from "./views/Browse";
import { Library } from "./views/Library";
import { PlaylistBar as PlaylistBarView } from "./components/PlaylistBar";
import { useMotion } from "./components/motion";
import { api, CLIENT_ID, clipSweepHold, steamPageUrl } from "./api/client";
import { startFreezeLog } from "./debug/freezeLog";
import { WallpaperBg } from "./components/WallpaperBg";
import { SortFilterButton } from "./components/SortFilterButton";
import { BUTTONS_NARROW, useNarrow } from "./hooks/useTopbarCompact";
import { MERGED_SORTS, WS_LIST_SORTS, WS_SORT_OPTIONS, mergedSortValue, wsSortPatch, wsSortValue } from "./components/workshopFilter";
import { effectiveLocalSort, localSortOptions } from "./views/localSet";
import { Segmented } from "./components/Segmented";
import LibraryOpsLine from "./components/LibraryOpsLine";
import { TopbarSearch } from "./components/TopbarSearch";
import { BrowseLocate, LocateButton } from "./components/LocateButton";
import { ImportButton, ImportDrop } from "./components/ImportButton";
import { webLink } from "./components/importPick";
import { Intro as IntroView } from "./components/Intro";
import { Logo } from "./components/Logo";
// PERF: code-split the bits not on the first paint (Settings is the 3rd tab; Steam/Error/Drain are
// rarely-shown overlays; DebugHud only matters under LIASCAPE_DEBUG_IPC). Keeps the initial parse
// small + lets Electron's V8 code cache hit the stable vendor chunk across launches. The item sidebars stay eager (their
// views import them).
// PERF: memo'd like the other pages and the playlist bar: App reads the whole store, so without it every store change
// (a sidebar focus, a status line, a download tick) re-rendered the page — the playlist bar's every item with it
// (dnd-kit's context reaches each one past its memo). Guard: probe-layout perf:sidebar.
const Settings = memo(lazy(() => import("./views/Settings").then((m) => ({ default: m.Settings }))));
const PlaylistBar = memo(PlaylistBarView);
// the window's opening: reads only its own slice, so App's re-renders pass it by
const Intro = memo(IntroView);
const SteamModal = lazy(() => import("./components/SteamModal").then((m) => ({ default: m.SteamModal })));
const SteamPasswordModal = lazy(() => import("./components/SteamPasswordModal").then((m) => ({ default: m.SteamPasswordModal })));
const SteamTodoPanel = lazy(() => import("./components/SteamTodoPanel").then((m) => ({ default: m.SteamTodoPanel })));
const ErrorModal = lazy(() => import("./components/ErrorModal").then((m) => ({ default: m.ErrorModal })));
const BaseSceneConfirm = lazy(() => import("./components/BaseSceneConfirm").then((m) => ({ default: m.BaseSceneConfirm })));
const ImportDialog = lazy(() => import("./components/ImportDialog").then((m) => ({ default: m.ImportDialog })));
const DebugHud = lazy(() => import("./debug/DebugHud").then((m) => ({ default: m.DebugHud })));

type Tab = "browse" | "library" | "settings";
const TAB_ORDER: Tab[] = ["browse", "library", "settings"];
const SORTS = ["Name A–Z", "Name Z–A", "Videos first", "Scenes first", "Newest", "Oldest"].map((l, i) => ({ value: String(i), label: l }));
// API: the Browse tab hovered or focused while it shows the Workshop: Steam's anonymous session connects ahead of the page the
// user is about to ask for (api.steamWarm). Guard: probe-steam browse:warm
const warmWorkshop = () => { if (useStore.getState().isWorkshop()) api.steamWarm(); };
const BROWSE_SORTS =["Default", "Name A–Z", "Name Z–A", "Videos first", "Scenes first", "Newest", "Oldest"].map((l, i) => ({ value: String(i), label: l }));

// API: a subscribe that failed after its request answered (WS subscribe-progress names the item by its Workshop id alone)
function subscribeFailed(id: string, error: string) {
  const st = useStore.getState(), key = steamPageUrl(id);
  const title = (st.wallpapers.find((w) => w.workshopId === id) ?? st.libraryItems.find((i) => i.workshopId === id))?.title ?? "it";
  st.tell(`Couldn't subscribe to ${title}: ${error}`, { not: st.wallpapers.some((w) => w.workshopId === id) ? "browse" : undefined });
  st.failItem(key, `Couldn't subscribe: ${error}`, () => { void useStore.getState().subscribeWorkshop(id, title); });
}

export default function App() {
  // PERF: only what App reads (useShallow: the store's actions are stable, so the state fields decide), never the whole
  // store: a Library filter change or a selection re-rendered App and its top bar's ~30 icons. Guard: probe-filters lib:interplay
  const s = useStore(useShallow((st) => ({ viewKey: st.viewSources().map((x) => x.index).join(), anyShown: st.browseScope() !== null, browseFilter: st.browseFilter, browseFocus: st.browseFocus, browseScope: st.browseScope, browseSort: st.browseSort, bumpWsState: st.bumpWsState, focusLib: st.focusLib, pickLib: st.pickLib, init: st.init, itemChangedByBackend: st.itemChangedByBackend, libQuery: st.libQuery, libSort: st.libSort, libraryItems: st.libraryItems, loadLibrary: st.loadLibrary, loading: st.loading, mergeSettings: st.mergeSettings, onPwCode: st.onPwCode, onPwError: st.onPwError, onSignedIn: st.onSignedIn, playingPath: st.playingPath, query: st.query, reload: st.reload, resync: st.resync, selected: st.selected, setBrowseFilter: st.setBrowseFilter, setBrowseSort: st.setBrowseSort, setDownload: st.setDownload, setKept: st.setKept, setLibQuery: st.setLibQuery, setLibSort: st.setLibSort, setLibraryOps: st.setLibraryOps, setPlaying: st.setPlaying, setQrPng: st.setQrPng, setQuery: st.setQuery, setSetting: st.setSetting, setStatus: st.setStatus, tell: st.tell, setSteamTodo: st.setSteamTodo, setSubProgress: st.setSubProgress, setWsListSort: st.setWsListSort, settings: st.settings, sources: st.sources, stop: st.stop, syncPlaylist: st.syncPlaylist, undo: st.undo, undoDepth: st.undoDepth, wsList: st.wsList, wsListSort: st.wsListSort, localSetOn: st.localSetOn(), scopeNow: st.browseScope(), libInc: st.setModes().lib === "inc", localSort: st.localSort, setLocalSort: st.setLocalSort })));
  const motion = useMotion(); // "Smooth window animations" && !prefers-reduced-motion
  const narrow = useNarrow(BUTTONS_NARROW); // the top bar's labelled buttons show their icons only (index.css .tb-label)
  // COOL: the tab switch slides — the active pill glides under the tabs, the new page slides in from the side it's on
  // (index.css `.tab-pill`, `.app[data-tab-dir]`; transform + opacity only; :root.no-motion → the pill jumps, the page
  // fades in place). No direction until
  // the first switch, so the app's first page doesn't slide in.
  // PERF: `picked` is the tab the user chose — the pill and the tab's label follow it in the click's own frame; `tab` (the
  // page, its top-bar controls and the slide direction) follows it in a background render (useDeferredValue), which
  // React splits into short slices: building a page (the library's ~170 cards) no longer holds the click's frame, the
  // pill already glides meanwhile. The direction travels with the page: changing it under the old page would restart
  // its slide-in. Guard: probe-layout perf:tabs, tabs:slide.
  const [picked, setPicked] = useState<{ tab: Tab; dir: "l" | "r" | null }>({ tab: "library", dir: null });
  const shown = useDeferredValue(picked);
  const tab = shown.tab, tabDir = shown.dir;
  const setTab = (t: Tab) => {
    if (t !== picked.tab) setPicked({ tab: t, dir: TAB_ORDER.indexOf(t) > TAB_ORDER.indexOf(picked.tab) ? "r" : "l" });
  };
  // While Settings shows, a "Video preview quality" change waits: the library is re-made at the new quality only once
  // the user leaves Settings (ClipStore.HoldSweep). The hold is a lease the backend drops on its own (60 s), so it is
  // renewed while Settings shows. Guard: scripts/test-clip-sweep.sh (hold), probe-libops libops:hold.
  const onSettings = picked.tab === "settings";
  useEffect(() => {
    if (!onSettings) return;
    void clipSweepHold(true);
    const t = setInterval(() => void clipSweepHold(true), 20_000);
    return () => { clearInterval(t); void clipSweepHold(false); };
  }, [onSettings]);
  // "Use the Steam app" keeps its Steam connection while the window is open (hooks/useSteamAppPresence.ts)
  useSteamAppPresence(s.settings?.workshopDownloadMode === "steamapp");
  // PERF: the Library page and the playlist bar stay mounted once shown, hidden (React's <Activity>: display none) while
  // another tab shows. A switch back reveals them instead of building their ~1,000 components and DOM again: about half the
  // missed frames of a switch, at 240 Hz and at 4× CPU / 60 Hz. Hidden, their effects are cleaned up (key handlers,
  // observers, timers: they listen to nothing), and leaving the page resets what a fresh one starts without
  // (hooks/useResetOnLeave.ts). Its sidebar stays mounted too: `data-page` (the tab shown) lets index.css dock only the shown
  // page's own. Browse and Settings are built on each visit, before the kept page in the document, so a query for the first
  // `.scroll` / card finds the page showing. Guard: probe-layout perf:tabs, tabs:keep
  const [libKept, setLibKept] = useState(tab === "library");
  if (tab === "library" && !libKept) setLibKept(true);
  const showInLibrary = useStableFn((p: string) => { s.focusLib(p); setTab("library"); });
  const showInBrowse = useStableFn(() => setTab("browse"));
  // a tab asked for from a page (the Library's welcome, a tip's link: store navigate)
  const nav = useStore((st) => st.nav);
  useEffect(() => { if (nav) setTab(nav.tab); }, [nav?.n]); // eslint-disable-line

  useEffect(() => { s.init().catch(console.error); }, []); // eslint-disable-line
  useEffect(() => { startFreezeLog(); }, []); // diagnostic heartbeat → ~/.cache/liascape/freeze.log (catches the wedge)

  // backend push events → targeted store updates
  const onEvent = useCallback((e: LiascapeEvent) => {
    if (e.type === "download-progress") { s.setDownload(e.payload.id, e.payload.value, e.payload.status, e.payload.cooldownMs ?? undefined); if (e.payload.done) s.bumpWsState(); }
    // the Browse sidebar's Subscribe: its step while it runs, then the toggle re-reads its state
    else if (e.type === "subscribe-progress") {
      const p = e.payload;
      s.setSubProgress(p.id, p.done ? null : { value: p.value, status: p.status });
      if (p.done) { s.bumpWsState(); if (p.error) subscribeFailed(p.id, p.error); }
    }
    else if (e.type === "wallpaper-changed") s.setPlaying(e.payload.path, e.payload.screen);
    // every screen and the rules on All: the carousel, and a selection whose screen went moves to All
    else if (e.type === "screens-changed") useStore.getState().setScreens(e.payload);
    // (a page's own save comes back with its id: skipped, a newer flip of its own may be on its way)
    else if (e.type === "settings-changed") { const { client, ...p } = e.payload; if (client !== CLIENT_ID) s.mergeSettings(p); }
    else if (e.type === "pause-changed") useStore.getState().setWallpaperPaused(e.payload.paused);
    // liascape-player's low-VRAM hold took the wallpapers or let go: the now-playing line says so while it holds
    else if (e.type === "vram-hold") useStore.getState().setVramHold(e.payload.message);
    // (with a `screen`, that screen's own playlist holds, not All's)
    else if (e.type === "toggle-loop-current") { s.setKept(e.payload.screen ?? "all", e.payload.keep); s.tell(e.payload.message, { error: false }); }
    else if (e.type === "steam-qr") s.setQrPng(e.payload.png);
    else if (e.type === "workshop-favorites") useStore.getState().favoritesChanged(e.payload.version);
    else if (e.type === "steam-signed-in") s.onSignedIn(e.payload);
    // API: the sign-in ended (here or by Steam): the Unsubscribe controls follow (SteamOps.SignInLost)
    else if (e.type === "steam-status") useStore.setState({ steam: e.payload });
    // API: Steam's cooldown started, grew or ended (SteamOps.CooldownChanged): every notice counts down to it, or leaves
    else if (e.type === "steam-cooldown") useStore.getState().steamCooldown(e.payload.cooldownMs);
    // in the sign-in window that is open (components/SteamModal.tsx), or the Steam row in Settings
    else if (e.type === "steam-qr-error") useStore.getState().notify("steam:signin", "Couldn't sign in to Steam: " + e.payload.message, 8000, true);
    // the password sign-in's steps (SteamPasswordModal)
    else if (e.type === "steam-login-code") s.onPwCode(e.payload);
    else if (e.type === "steam-login-error") s.onPwError(e.payload.message);
    // the unsubscribes reaching Steam: their count is the library's "unsubscribe" operation (library-ops, the top bar's words
    // and line); here only the end. What the drain wants the user to know: what to click in the Steam app (the fallback order's
    // last step), up while its to-do is (said before this event), or that Steam is limiting requests
    else if (e.type === "unsub-progress") {
      const p = e.payload, error = p.error ? "Couldn't unsubscribe on Steam: " + p.error : null;
      if (p.finished && p.message) { if (p.openedInSteam) useStore.getState().setTodoStatus(p.message); else s.setStatus(p.message); }
      else if (p.finished && error) s.setStatus(error);
      // and on the items asked for (their Browse card and sidebar). A page opened in Steam is the to-do panel's to explain
      if (p.finished) { useStore.getState().unsubEnded(error ?? (p.openedInSteam ? null : p.message ?? null)); s.bumpWsState(); }
    }
    else if (e.type === "steam-todo") { s.setSteamTodo(e.payload); s.bumpWsState(); }
    else if (e.type === "library-synced") { s.loadLibrary(); s.bumpWsState(); }
    // API: the hidden cards changed (a Hide, an Unhide, an Undo; here or in another window): the grids follow
    else if (e.type === "hidden-changed") useStore.getState().setHidden(e.payload);
    else if (e.type === "library-item-changed") {
      const { path, client, ...changed } = e.payload;
      // this page's own save: its values are here already, and may have moved on; the stamp is news. Guard: probe-sidebar lib:otherPage
      s.itemChangedByBackend(path, client === CLIENT_ID ? { scenePropsVersion: changed.scenePropsVersion } : changed);
    }
    // the library's background operations (the clip sweep, Steam's tags, frame sizes): the top bar's progress line
    else if (e.type === "library-ops") s.setLibraryOps(e.payload.ops);
    // the imports that didn't end in the library: the error modal names them on any tab (components/ErrorModal.tsx)
    else if (e.type === "import-failures") setImportFailures(e.payload.failures);
    // the scene-loudness queue: its count runs on the top bar's progress line (library-ops "scene-loudness"); its end beside
    // Settings' "Audio normalization" row (views/Settings.tsx), and on the Library's line
    else if (e.type === "scene-loudness-progress") {
      const p = e.payload;
      if (p.finished) {
        const t = p.cancelled ? "Stopped estimating scene loudness" : `Estimated the loudness of ${p.done === 1 ? "1 scene" : `${p.done} scenes`}`;
        useStore.getState().notify("settings:sceneLoudness", t); s.setStatus(t);
      }
    }
    // liascape-player's VRAM guard stopped a scene (not a crash — it stays playable): say why
    else if (e.type === "scene-vram-stopped") {
      const t = useStore.getState().libraryItems.find((i) => i.videoPath === e.payload.path)?.title ?? e.payload.path.replace(/^.*\/|\.[^./]+$/g, "");
      s.tell(`Stopped ${t}: ${e.payload.message}`); // held: the rotation's switch off it lands right after
    }
    // no scene can play here (the scene renderer is missing), or they can again: every scene and preset card greys with the
    // reason or comes back (store unplayableReasonOf); said once when it starts, on every tab. No crash mark.
    else if (e.type === "scenes-blocked") {
      const st = useStore.getState(), was = st.scenesBlocked;
      st.setScenesBlocked(e.payload.reason);
      if (e.payload.reason && e.payload.reason !== was) s.tell(`Scenes can't play: ${e.payload.reason[0].toLowerCase()}${e.payload.reason.slice(1)}`);
    }
    // a scene broke for good (liascape-player: past its restart budget) — the backend marked it crashed in its index:
    // its card shows it at once, not at the next library reload
    else if (e.type === "scene-crashed") s.itemChangedByBackend(e.payload.path, { hasCrashed: true });
    // another client (a script, a second window) saved the bar shown here: a stale one would save itself back over it (one
    // not shown is read when it is)
    else if (e.type === "playlist-changed" && e.payload.client !== CLIENT_ID && (e.payload.screen ?? "all") === useStore.getState().barTarget()) s.syncPlaylist();
  }, []); // eslint-disable-line
  // the backend came back (a restart under the open page): re-read everything it mirrors; a Browse list the outage
  // left empty loads again
  const onReconnect = useCallback(() => {
    s.resync().catch(() => {});
    void readImportFailures();
    const st = useStore.getState();
    if (!st.wallpapers.length && !st.loading && st.sources.length) s.reload().catch(() => {});
  }, []); // eslint-disable-line
  useEvents(onEvent, onReconnect);
  // what failed while no page was open; once the socket is up, so none falls between this read and the first event
  useEffect(() => { void eventsOpened.then(readImportFailures); }, []);

  // FREEZE FIX: pause all gif animation when the window is hidden OR loses focus (you fullscreen
  // another app over it). On X11 an occluded window keeps reporting visible, so without this the
  // autoplay gifs decode forever in the background → ThreadPool backlog → eventual main-thread wedge.
  // focus/blur fire even when the window is merely occluded (another app took focus), unlike
  // visibilitychange. See store.appActive — gif `active` gates AND this.
  useEffect(() => {
    const sync = () => useStore.setState({ appActive: document.visibilityState === "visible" && document.hasFocus() });
    sync();
    for (const ev of ["visibilitychange", "focus", "blur"] as const) addEventListener(ev, sync, true);
    // authoritative WM signal from the Electron main process (preload window.liascape.onActiveChange) — fires
    // on real focus changes even when X11 occlusion keeps the DOM reporting "visible".
    (window as unknown as { liascape?: { onActiveChange?: (cb: (v: boolean) => void) => void } }).liascape?.onActiveChange?.(
      (v) => useStore.setState({ appActive: v }));
    return () => { for (const ev of ["visibilitychange", "focus", "blur"] as const) removeEventListener(ev, sync, true); };
  }, []);

  // ThumbnailAspect drives thumb aspect-ratio. Column count is per-container (useGridFit:
  // derived from window size + CardSize target count + aspect → constant visible count on resize).
  useEffect(() => {
    // only an explicit 16:9 is widescreen; before the settings load it's the real default, 1:1 (useGridFit's rule)
    const aspect = s.settings?.thumbnailAspect === "16:9" ? "16 / 9" : "1 / 1";
    document.documentElement.style.setProperty("--thumb-aspect", aspect);
  }, [s.settings?.thumbnailAspect]);

  // Chrome (bars/modals/dropdowns) goes translucent ONLY when the live wallpaper is behind every tab;
  // otherwise it's fully opaque. Drives the :root.bg-live translucency vars (--tr / --tr-strong).
  useEffect(() => {
    document.documentElement.classList.toggle("bg-live", !!s.settings?.liveWallpaperBehindAllTabs);
  }, [s.settings?.liveWallpaperBehindAllTabs]);

  // Settings → Look & feel → "Glow effects": off = :root.no-glow, which index.css turns every glow off under (default on —
  // the class is set only once the saved settings say `false`)
  useEffect(() => {
    document.documentElement.classList.toggle("no-glow", s.settings?.glows === false);
  }, [s.settings?.glows]);
  // Settings → Look & feel → "Text shadow": on = :root.text-shadow, a subtitle shadow on every letter (index.css)
  useEffect(() => {
    document.documentElement.classList.toggle("text-shadow", s.settings?.textShadow === true);
  }, [s.settings?.textShadow]);
  // COOL: "Smooth window animations" off, or the OS asks for reduced motion → :root.no-motion: nothing moves, what appears,
  // leaves or swaps fades (index.css; docs/decisions.md § "Fade, never move, with motion off"); the morphs read useMotion()
  // The switch itself shows nothing: it swaps the name of every appear animation that already ran (the page's, an open
  // panel's, the Settings sections'), and CSS restarts a renamed animation — the page would fade or slide in again. So
  // what the switch just started is finished at once (loops excepted; the window's opening keeps the look it started with:
  // components/Intro.tsx). Guard: probe-layout motion:switch
  useEffect(() => {
    const root = document.documentElement;
    if (root.classList.contains("no-motion") === !motion) return;
    root.classList.toggle("no-motion", !motion);
    for (const a of document.getAnimations())
      if (a.pending && a instanceof CSSAnimation && a.effect?.getTiming().iterations !== Infinity
        && !(a.effect instanceof KeyframeEffect && a.effect.target?.closest(".intro"))) a.finish();
  }, [motion]);

  // a web link pasted on the Library (Ctrl+V outside a text field, no dialog or menu open) opens the import from a link on it;
  // any other paste is left alone. Guard: --probe probe-import.js import:link:paste
  useEffect(() => {
    if (tab !== "library") return;
    const onPaste = (e: ClipboardEvent) => {
      const at = e.target instanceof Element ? e.target : null;
      if (at?.closest("input, textarea, [contenteditable]:not([contenteditable=false])") || document.querySelector(".modal-backdrop, .ctx-pop")) return;
      const url = webLink(e.clipboardData?.getData("text/plain"));
      if (!url) return;
      e.preventDefault();
      useStore.getState().openLink(url);
    };
    addEventListener("paste", onPaste);
    return () => removeEventListener("paste", onPaste);
  }, [tab]);

  const anyPlays = useStore(anyPlaying);
  // Browse's view: the sources its grid merges (the Sources section's ticks); alone, a source keeps its own search words and sort
  const view = s.viewKey ? s.viewKey.split(",").map((i) => s.sources.find((x) => x.index === +i)!).filter(Boolean) : [];
  const src = view.length === 1 ? view[0] : null;
  const stopWords = useStore((st) => usedScreens(st.screens).length > 1) ? "Stop all" : "Stop";
  const bgAllTabs = !!(s.settings?.liveWallpaperBehindAllTabs);
  return (
    <div className="app" data-page={tab} data-tab-dir={tabDir ?? undefined}>
      {/* live wallpaper behind the UI — Settings always, or every tab when the advanced toggle is on */}
      {(tab === "settings" || bgAllTabs) && <WallpaperBg />}
      <div className="topbar">
        <Logo where="topbar" />
        <div className="tabs" style={{ "--tab-i": TAB_ORDER.indexOf(picked.tab) } as React.CSSProperties}>
          <span className="tab-pill" aria-hidden />
          {TAB_ORDER.map((t) => (
            <button key={t} className={`tab${picked.tab === t ? " active" : ""}`} onClick={() => setTab(t)}
              onPointerEnter={t === "browse" ? warmWorkshop : undefined} onFocus={t === "browse" ? warmWorkshop : undefined}>
              {t[0].toUpperCase() + t.slice(1)}
            </button>
          ))}
        </div>

        {tab === "settings" && (
          <Segmented className="level-pills" label="Settings level" attrs={{ "data-settings-level": levelOf(s.settings?.settingsLevel) }}
            value={levelOf(s.settings?.settingsLevel)} onChange={(l) => s.setSetting("settingsLevel", l)}
            options={LEVELS.map((l) => ({ value: l, label: LEVEL_LABEL[l], attrs: { "data-level": l } }))} />
        )}
        {/* nothing to refresh with every source switched off (Browse says so in the grid) */}
        {tab === "browse" && s.anyShown && <button className="mini tb-refresh" aria-label="Refresh" onClick={() => s.reload()}><RefreshCw size={16} /></button>}

        <div className="spacer" />

        {/* the screen carousel: where a Library click applies, in the room the bar's flexible parts keep (index.css
            .screen-slot: the search reads it before it stays open) */}
        <div className="screen-slot"><ScreenCarousel /></div>
        {/* what plays and what stopped it, and any failure this tab shows nowhere else, hanging under the carousel's place
            (there before the screens are read too); the Library's line says it there. Guard: probe-libops notice:everyTab */}
        <Notice slot="screens" tab={tab} off={tab === "library"} />

        {s.undoDepth > 0 && <button className="btn ghost ico glow-pulse" aria-label="Undo" title={narrow ? "Undo" : undefined} onClick={() => s.undo()}><Undo2 size={14} /><span className="tb-label">Undo</span></button>}
        {/* why an Undo was refused, hanging under the button (the Library's line says it there) */}
        <Notice slot="undo" off={tab === "library"} />

        {/* Stop — red/danger with a soft glow */}
        {/* Stop, pause and mute stay player-wide: with several screens it says so */}
        {anyPlays && <button className="btn danger ico glow-stop" aria-label={stopWords} title={narrow ? stopWords : undefined} onClick={() => s.stop()}><Square size={14} fill="currentColor" /><span className="tb-label">{stopWords}</span></button>}

        {/* "Go to selected": glides the grid to the card whose sidebar is open and rings it, like the Library's go to playing */}
        {tab === "browse" && <BrowseLocate focus={s.browseFocus} motion={motion} />}
        {/* a Workshop list (a creator's, a scene's presets) has no search: Steam can't search them. A local set (a Yours
            row ✓, views/localSet.ts) searches itself, inside a list too. Guard: probe-steam yours:search, yours:inList */}
        {tab === "browse" && view.some((x) => x.supportsSearch) && (!(src?.supportsTagFilter && s.wsList) || s.localSetOn)
          && <TopbarSearch placeholder={src ? `Search ${src.name}…` : "Search Browse…"} value={s.query} onChange={s.setQuery} />}
        {/* the filter panel's toggle + the sort, one split button (the Workshop's period is in its sort menu) */}
        {tab === "browse" && (
          <SortFilterButton page="browse" scope={s.scopeNow}
            sort={s.localSetOn ? { value: effectiveLocalSort(s.localSort, s.libInc), options: localSortOptions(s.libInc), onChange: s.setLocalSort }
              : src?.supportsTagFilter && s.wsList ? { value: s.wsListSort, options: WS_LIST_SORTS, onChange: (v) => s.setWsListSort(v === "toprated" ? "toprated" : "lastupdated") }
              : src?.supportsTagFilter ? { value: wsSortValue(s.browseFilter), options: WS_SORT_OPTIONS, onChange: (v) => s.setBrowseFilter(wsSortPatch(v)) }
              : src?.supportsSorting ? { value: String(s.browseSort), options: BROWSE_SORTS, onChange: (v) => s.setBrowseSort(+v) }
              // more than one source, or one with a popular order of its own: Newest merges by date, Popular interleaves
              // (store/browseMerge.ts). Guard: probe-filters src:sort
              : view.length > 1 || src?.supportsPopular ? { value: mergedSortValue(s.browseFilter), options: MERGED_SORTS, onChange: (v) => s.setBrowseFilter(wsSortPatch(v)) }
              : null} />
        )}
        {tab === "library" && (
          <>
            {/* "Go to playing": glides the grid to the playing wallpaper's card, rings it, and selects it with its sidebar open
                (store pickLib: a click's selection, without the apply); a card the view hides is left alone */}
            <LocateButton target="library" label="Go to the playing wallpaper" disabled={!s.playingPath}
              title={s.playingPath ? "Show the playing wallpaper in the library" : anyPlays && s.selected === "all" ? "Each screen has its own wallpaper: pick a screen to find it" : "Nothing is playing"}
              onClick={() => {
                if (!s.playingPath || !glideTo(document.querySelector<HTMLElement>(".lib-scroll"), ".card.playing", "y", motion)) s.setStatus("The playing wallpaper isn't in this view", true);
                else s.pickLib(s.playingPath);
              }} />
            {/* Import: a folder (its chevron: files), shown in the import dialog before anything lands */}
            <ImportButton narrow={narrow} />
            <TopbarSearch placeholder="Search library…" value={s.libQuery} onChange={s.setLibQuery} />
            <SortFilterButton page="library" scope={s.libraryItems.length ? "library" : null}
              sort={{ value: String(s.libSort), options: SORTS, onChange: (v) => s.setLibSort(+v) }} />
          </>
        )}
      </div>

      {s.loading && <div className="loadbar" />}
      <LibraryOpsLine show={tab !== "browse"} />

      {/* each grid view renders its own item sidebar next to its .scroll (components/SidePanel.tsx) */}
      <LayoutGroup>
        {tab === "browse" && <Browse onShowInLibrary={showInLibrary} />}
        {tab === "settings" && <Suspense fallback={<div className="loadbar" />}><Settings /></Suspense>}
        {libKept && <Activity mode={tab === "library" ? "visible" : "hidden"}><Library onShowInBrowse={showInBrowse} /></Activity>}

        {libKept && <Activity mode={tab === "library" ? "visible" : "hidden"}><PlaylistBar /></Activity>}

      </LayoutGroup>
      <Suspense fallback={null}>
        <SteamModal />
        <SteamPasswordModal />
        <SteamTodoPanel />
        <ErrorModal />
        <BaseSceneConfirm />
        <ImportDialog />
        <DebugHud setTab={(t) => setTab(t as Tab)} getScroll={() => document.querySelector<HTMLElement>(".scroll")} />
      </Suspense>
      <ImportDrop />
      <Intro />
    </div>
  );
}
