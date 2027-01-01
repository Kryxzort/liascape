import { create } from "zustand";
import {
  steamPageUrl, api, ApiError, HiddenUnreadError, type Source, type Wallpaper, type Theme, type LibraryItem, type PlaylistSettings, type WorkshopFilter, type SteamTodo,
  type LibraryOp, type CacheCleared, type WsList, type WsListSort, type FavoritesState, type LinkTarget,
  type UndoDepth, type TrashId, type HiddenState, type HiddenEntry, type HiddenScope, type HideEntry, type ScreenView, type ScreensView, type BrowseLine, type BrowseSort,
  type SavedSettings, type SettingKey,
} from "../api/client";
import { FIRST_MS, HOLD_MS, drain, frontier, holding, landed, newStream, pending, stoppedShort, unplaced, wantsPage, type MergeMode, type Stream } from "./browseMerge";
import {
  DEFAULT_LOCAL_SORT, FAVORITES_TAG, HIDDEN_TAG, LIBRARY_TAG, isLocalSet, isLocalSort, setModesOf, type LocalSort, type SetModes,
} from "../views/localSet";
import { eventsOpened } from "../api/events";
import { actionBlocked, isWorkshopItem } from "../components/subscribeMode";
import { isLightBg } from "../themeLight";
import { playlistBars } from "./playlistBar";
import { screenEdits } from "./screenEdits";
import { itemEdits } from "./itemEdits";
import { DOWNLOAD_HELD } from "../components/downloadStatus";

// what the item sidebar's picture shows (SideMedia's preview switch): the gif / webp, a video, the YouTube trailer, or the still
export type PreviewKind = "gif" | "video" | "youtube" | "image";

// what the backend gets: the filter without the UI-only "@" pseudo-tags (views/localSet.ts LIBRARY_TAG, FAVORITES_TAG)
export const wireFilter = (f: WorkshopFilter): WorkshopFilter =>
  ({ ...f, include: f.include.filter((t) => !t.startsWith("@")), exclude: f.exclude.filter((t) => !t.startsWith("@")) });
// the filter panel docks beside the grid from this width; below it, it floats over the grid. The item sidebar's own breakpoint
// (index.css `.side-panel`): the two take turns on the right, so a swap between them never changes the grid.
export const WF_DOCK_QUERY = "(min-width: 900px)";
export type FilterPage = "browse" | "library";
// where a notice shows (components/Notice.tsx): Browse's grid (components/GridMsg.tsx), Steam's sign-in window, the Steam to-do
// panel, a Settings row, "screen" in the carousel's settings popover; "undo" and "screens" hang under the top bar on the tabs without the Library's line: "undo" under its Undo,
// "screens" under the screen carousel, for what plays and whatever else the user learns nowhere on that tab (`tell`)
export type NoticeSlot = "browse:grid" | "screen" | "steam:signin" | "steam:todo" | "undo" | "screens" | `settings:${string}`;
type Tab = "library" | "browse" | "settings";
// An item's key in `downloadFailed`, the same for its Browse card, whichever source lists it, and the library's copy: its Steam
// page, else the page (or the folder) it came from
export const failKeyOf = (x: { workshopId?: string | null; pageUrl?: string | null; sourceId?: string | null; videoPath?: string }) =>
  x.workshopId ? steamPageUrl(x.workshopId) : x.pageUrl || x.sourceId || x.videoPath || "";
// what the backend gets for the Workshop's list: only while the Workshop is ticked, never the field's name / avatar / scene
const wireList = (s: { wsList: WsList; wsListSort: WsListSort; isWorkshop(): boolean }) =>
  s.wsList && s.isWorkshop() ? { kind: s.wsList.kind, id: s.wsList.id, sort: s.wsListSort } : undefined;
// Workshop presets can be listed and played: scene support on (the backend's SteamWorkshopService.AllowPresets). Browse
// offers its Preset option and a scene's Presets row only then. Guard: probe-filters filter:preset:offered, probe-steam
// ws:presetsHidden
export const presetsOn = (settings: SavedSettings | null) => !!settings?.allowScenes;
// API: a source Browse offers: its own condition (`ready`) and Settings' switch for it (`sourcesOn` by its name, none saved =
// its default), read from the store's settings so a flip in Settings reaches Browse at once, with no /sources read. The
// backend's IBrowseSource.AvailableWith is the same rule. Guard: probe-settings sources:live
export const sourceOn = (x: Pick<Source, "name" | "onByDefault">, settings: SavedSettings | null) =>
  (settings?.sourcesOn as Record<string, boolean> | undefined)?.[x.name] ?? x.onByDefault;
const sourceShown = (x: Source, settings: SavedSettings | null) => x.ready && sourceOn(x, settings);
export const shownSources = (s: { sources: Source[]; settings: SavedSettings | null }) =>
  s.sources.filter((x) => sourceShown(x, s.settings));
export const PRESET_TAG = "Preset";
// the favourites can be read only for a signed-in account Steam hasn't rejected: otherwise the row is dimmed, a saved ✓ / ✕
// stays (it comes back with the sign-in) but means nothing, and it can only be cleared
export const favoritesUsable = (steam: State["steam"]) => !!steam?.signedIn && !steam.rejected;
// the Favourites row reads as signed out only once Steam's status is known: before it (or when /steam/status couldn't be read,
// steam null) "Sign in to Steam" would be a guess, so the row isn't dimmed, and a ✓ / ✕ set meanwhile takes effect once the
// status says signed in (setTagState). Guard: probe-steam yours:steamUnknown, yours:steamLate
export const favoritesSignedOut = (steam: State["steam"]) => steam !== null && !favoritesUsable(steam);
// a usable Favourites row is on in the page's filter: Browse showing the Workshop, or the Library (the favourites' load line follows it)
export type FavScope = "workshop" | "library";
export const favoritesRowOn = (s: State, scope: FavScope) =>
  scope === "library" ? setModesOf(s.libFilter, favoritesUsable(s.steam)).fav !== null : s.isWorkshop() && s.setModes().fav !== null;
// a usable Favourites row is on in the Workshop's filter or the Library's: the favourites copy is wanted, and kept current
const favoritesWanted = (s: Pick<State, "steam" | "browseFilter" | "libFilter">) =>
  favoritesUsable(s.steam) && (setModesOf(s.browseFilter, true).fav !== null || setModesOf(s.libFilter, true).fav !== null);
// Why a library item can't play now, or null: a preset's own reason (GET /library `presetReason`), else, for a scene or a
// preset, why it can't play a scene here (the store's scenesBlocked: the scene renderer is missing — GET /current, WS
// scenes-blocked). The card greys with it, the sidebar says it, a click plays nothing. Guard: probe-sidebar
// lib:preset:needsBase, lib:scenesBlocked
// A Workshop download Steam left empty comes first: nothing else makes it play. Guard: probe-sidebar lib:incomplete
export const unplayableReasonOf = (i: Pick<LibraryItem, "isPreset" | "presetReason" | "isScene" | "downloadIncomplete">, scenesBlocked: string | null) =>
  (i.downloadIncomplete ? DOWNLOAD_INCOMPLETE : null) ?? i.presetReason ?? ((i.isScene || i.isPreset) && scenesBlocked ? scenesBlocked : null);
// API: Helpers/LibraryService.cs IncompleteReason, word for word
export const DOWNLOAD_INCOMPLETE = "Download incomplete";
// Which Workshop action a Redownload is (Web/RedownloadOps.cs): Steam's own folder is mended by a download; the library's own
// copy (a scene's copiedSceneDir, a video under workshop/) comes again by the one-off's route, with its rule
export const redownloadAction = (i: Pick<LibraryItem, "copiedSceneDir" | "videoPath" | "isScene">) =>
  (i.isScene ? !!i.copiedSceneDir : /\/library\/workshop\//.test(i.videoPath)) ? "oneOff" as const : "download" as const;
// the status line's "Can't play X: it needs its base scene" (a reason starts with a capital: it is also the card's tooltip);
// one that starts with a screen's name keeps its case
const cantPlay = (title: string, why: string, names: string[] = []) =>
  `Can't play ${title}: ${/^Needs /.test(why) ? "it n" + why.slice(1) : names.some((n) => why.startsWith(n)) ? why : why[0].toLowerCase() + why.slice(1)}`;
const DEFAULT_FILTER: WorkshopFilter = { sort: "trend", trendDays: 7, include: [], exclude: [], featureMatch: "all", genreMatch: "any" };

// persist browse view-state (source / filter / sort) across restarts — pure UI prefs, so localStorage
// (survives in Electron) rather than the backend settings.json.
const LS = {
  get<T>(k: string, d: T): T { try { const v = localStorage.getItem("liascape." + k); return v == null ? d : (JSON.parse(v) as T); } catch { return d; } },
  set(k: string, v: unknown) { try { localStorage.setItem("liascape." + k, JSON.stringify(v)); } catch { /* ignore */ } },
};

// the saved Workshop filter: include / exclude tag sets (the filter column). Anything malformed -> the default.
export type TagState = "inc" | "exc" | null;
// The filter column's three homes, each with its own filter (saved under its own key): the Workshop's goes to the backend,
// the local Wallpaper Engine folder's and the Library's filter what the page already holds (workshopFilter.ts localMatcher)
// "web": a web source (no tags of its own), whose column holds only the Hidden row: offered once a card of it is hidden
// (browseScope). Guard: probe-hidden hide:web
export type FilterScope = "workshop" | "weLocal" | "library" | "web";
const FILTER_KEY: Record<FilterScope, string> = { workshop: "browseFilter", weLocal: "weLocalFilter", library: "libFilter", web: "webFilter" };
function loadBrowseFilter(key = FILTER_KEY.workshop): WorkshopFilter {
  const raw = LS.get<Partial<WorkshopFilter> | null>(key, null);
  if (!raw || typeof raw !== "object") return { ...DEFAULT_FILTER };
  const strs = (a: unknown) => (Array.isArray(a) ? a.filter((x): x is string => typeof x === "string" && x !== "") : []);
  const sort = typeof raw.sort === "string" && raw.sort ? raw.sort : DEFAULT_FILTER.sort;
  const trendDays = typeof raw.trendDays === "number" && raw.trendDays > 0 ? raw.trendDays : DEFAULT_FILTER.trendDays;
  const featureMatch = raw.featureMatch === "any" ? "any" : "all";
  const genreMatch = raw.genreMatch === "all" ? "all" : "any";
  const include = [...new Set(strs(raw.include))];
  const exclude = [...new Set(strs(raw.exclude))].filter((t) => !include.includes(t)); // include XOR exclude
  return { sort, trendDays, include, exclude, featureMatch, genreMatch };
}
export const filterOf = (s: State, scope: FilterScope) =>
  scope === "library" ? s.libFilter : scope === "weLocal" ? s.weFilter : scope === "web" ? s.webFilter : s.browseFilter;
// The cards hidden from a grid (a card's right-click → Hide; api/client.ts HiddenState): the Library's by path, Browse's by page
// URL on the source they were hidden on. A grid leaves them out; its filter column's Hidden row (views/localSet.ts HIDDEN_TAG)
// ✓ shows only them, with Unhide in their menu: Browse's one Hidden row over every source its grid shows. Guard: probe-hidden hide:*
export const hiddenOnSources = (h: HiddenState, sources: readonly (string | undefined)[]) => {
  const out: Record<string, HiddenEntry> = {};
  for (const [k, e] of Object.entries(h.browse)) if (sources.includes(e.source ?? undefined)) out[k] = e;
  return out;
};
const NO_HIDDEN: HiddenState = { library: {}, browse: {} };

// Applies a theme's 16 colors to :root as CSS vars (ThemeService color keys).
// COOL: --accent also drives every glow in the app.
// PERF: a library re-read (closing the item sidebar re-reads it, a sync, a WS reopen) keeps every item object whose content
// didn't change — and the whole array when nothing did — so the grid's memo'd cards and the playlist bar's items don't all
// re-render for a reload that changed nothing. Guard: probe-layout perf:sidebar (close).
// "Unsubscribing from X. Undo brings it back.": what happens to the user's wallpapers and what they can do about it, never
// the backend's Undo window (unsubscribeInMs) it rides on. The message lasts that window's 5 s; an Undo after it still brings
// the item back and subscribes it again. Removed = it left the library too (the topbar's Undo is the library's trash).
// Guard: probe-steam side:unsub:names
function unsubStatus(what: string, n: number, removed: boolean): string {
  return `Unsubscribing from ${what}${removed ? `. Undo brings ${n === 1 ? "it" : "them"} back.` : ""}`;
}
const wallpapers = (n: number) => (n === 1 ? "1 wallpaper" : `${n} wallpapers`);
// API: a removal's `failed` = the items that stayed in the library (the trash couldn't take them: AppOps.Trash). The
// sentence goes in the error modal, which shows it whole until it's read: the status line cuts it off and drops it after 5 s.
// `subscribed`: the removal was to unsubscribe them too, and the backend keeps the subscription of an item that stays
// (AppOps.DeleteFromSource). Guard: probe-hidden unsub:failed
function notRemoved(failed: { title: string }[], subscribed = false): string {
  const one = failed.length === 1, them = one ? "it" : "them";
  return `Couldn't delete ${one ? failed[0].title : wallpapers(failed.length)}: Liascape couldn't move ${them} to the trash, so ${one ? "it stays" : "they stay"} in your library${subscribed ? ` and you're still subscribed to ${them}` : ""}. The disk may be full, or ${one ? "its folder" : "their folders"} read-only.`;
}

// API: an Undo's `failed` = the items still in the trash (AppOps.StepLeft): the step stays, in the backend's memory, so it can
// be tried again only until the app closes. `nameTaken`: another item has its name, and Undo brings it back once that one is
// deleted (its step comes before that delete's own: AppOps.Trash). Guard: probe-hidden undo:fails, undo:taken
function notRestored(failed: { title: string; nameTaken?: boolean }[]): string {
  const words = (f: { title: string }[], taken: boolean) => {
    const one = f.length === 1, what = one ? f[0].title : wallpapers(f.length), them = one ? "it" : "them", they = one ? "it's" : "they're";
    return taken
      ? `Couldn't restore ${what}: ${one ? "another wallpaper in your library has its name" : "other wallpapers in your library have their names"} now, so ${they} still in the trash. Delete ${one ? "that one" : "those"} and Undo brings ${them} back, until Liascape closes.`
      : `Couldn't restore ${what}: Liascape couldn't move ${them} back into your library, so ${they} still in the trash. The disk may be full, or your library folder read-only. Undo tries again, until Liascape closes.`;
  };
  return [true, false].map((taken) => [failed.filter((f) => !!f.nameTaken === taken), taken] as const).filter(([f]) => f.length > 0)
    .map(([f, taken]) => words(f, taken)).join("\n\n");
}

// the Undo window an unsubscribe waits out before Steam hears of it (API: `unsubscribeInMs`), a little early for clock skew
const unsubDue = (inMs: number | undefined) => Date.now() + Math.max(0, (inMs ?? 0) - 250);
// API: the backend takes removed items out of every bar (live, undo puts them back): they leave the bar here first so a save
// can't put them back, and once it has answered the bar is read again; an item that stayed in the library stays on the bars it
// was on, the one shown now or not (store/playlistBar.ts). `say` gets the answer at once, whatever that read takes: what went
// (`done`, its paths `gone`, also what this returns) and what stayed. A request that fails is said (`fail`) and its items are
// back on the shown bar at once; the library then tells which did go, only the answer lost. Guards: lint/playlist-bar.mjs,
// probe-hidden bar:failed
type Stayed = { videoPath: string; title: string }[];
async function removeItems<R extends { failed?: Stayed }>(items: LibraryItem[], post: () => Promise<R>, fail: (e: unknown) => void,
  say: (r: R, of: { done: LibraryItem[]; gone: ReadonlySet<string>; failed: Stayed }) => void): Promise<LibraryItem[]> {
  const t = await bars.trashStart(new Set(items.map((i) => i.videoPath)));
  let r: R;
  try { r = await post(); }
  catch (e) {
    fail(e);
    await bars.trashFailed(t, async () => {
      useStore.getState().loadLibrary().catch(() => {});
      // its own read: the store's may be dropped for a newer one still on its way
      return new Set((await api.library()).map((i) => i.videoPath));
    });
    return [];
  }
  const failed = r.failed ?? [], stay = new Set(failed.map((f) => f.videoPath)), done = items.filter((i) => !stay.has(i.videoPath));
  try { say(r, { done, gone: new Set(done.map((i) => i.videoPath)), failed }); }
  finally { await bars.trashEnd(t, stay); }
  return done;
}
// each item that stayed, on its own card and sidebar, its removal to try again
// "browse" while Browse's list holds the item (its key: failKeyOf), whose card then says what failed (failItem)
const onBrowse = (s: State, key: string): Tab | undefined => (s.wallpapers.some((w) => failKeyOf(w) === key) || (!!s.browseExtra && failKeyOf(s.browseExtra) === key) ? "browse" : undefined);
function failRemoval(get: () => State, items: LibraryItem[], failed: { videoPath: string }[], again: (i: LibraryItem) => void, subscribed = false) {
  for (const i of items) if (failed.some((f) => f.videoPath === i.videoPath)) get().failItem(failKeyOf(i), notRemoved([i], subscribed && !!i.subscribed), () => again(i));
}

// A removal whose request failed (the backend away, a 500): said as one whose answer names what stayed is, whole in the error
// modal and on each item with a Retry. Guard: probe-hidden bar:failed
function removalFailed(get: () => State, what: "delete" | "unsubscribe from", items: LibraryItem[], e: unknown, again: (i: LibraryItem) => void) {
  const why = whyFailed(e);
  get().setError(`Couldn't ${what} ${items.length === 1 ? items[0].title : wallpapers(items.length)}: ${why}.`);
  for (const i of items) get().failItem(failKeyOf(i), `Couldn't ${what} it: ${why}`, () => again(i));
}

function keepSame(prev: LibraryItem[], next: LibraryItem[]): LibraryItem[] {
  const old = new Map(prev.map((i) => [i.videoPath, i]));
  let same = prev.length === next.length;
  const out = next.map((n, k) => {
    const o = old.get(n.videoPath);
    const keep = o && JSON.stringify(o) === JSON.stringify(n) ? o : n;
    if (keep !== prev[k]) same = false;
    return keep;
  });
  return same ? prev : out;
}

// The theme's colours are kept for the next start too (a copy for the first frames only; settings.json decides): index.html
// applies it before the page's first frame, so the page paints in the user's theme from it, not in the default until the
// backend answers, and so does the window's opening (components/Intro.tsx). index.html's script maps the same 16 keys.
// Guard: probe-intro look:theme
function applyThemeVars(t: Theme) {
  LS.set("themeVars", t);
  const r = document.documentElement.style;
  const set = (k: string, v: string) => r.setProperty(k, v);
  set("--bg-base", t.bgBase); set("--bg-mantle", t.bgMantle); set("--bg-crust", t.bgCrust);
  set("--surface0", t.surface0); set("--surface1", t.surface1); set("--surface2", t.surface2);
  set("--text", t.textColor); set("--subtext", t.subtext); set("--muted", t.muted);
  set("--accent", t.accent); set("--accent-fg", t.accentFg); set("--accent-hover", t.accentHover);
  set("--danger", t.danger); set("--danger-bg", t.dangerBg); set("--success", t.success); set("--warn", t.warn);
  document.documentElement.classList.toggle("theme-light", isLightBg(t.bgBase));
}

const DEFAULT_PS: PlaylistSettings = {
  order: 0, overrideGlobalSettings: false, intervalSeconds: 0, switchWhenVideoEnds: true, maxPlaySeconds: 0,
  separateSceneTiming: true, switchScenesAfterSeconds: 1800, playlistStart: "start_over",
  transitionEnabled: false, transitionEffectIds: [], transitionDurationMs: 600, transitionDurationMaxMs: 0, transitionShuffle: true,
};

interface State {
  // browse
  // Browse's sources, and the ones ticked in its Sources section (by name, saved; browseOnly: the ticks a click on a name took
  // away, brought back by the same click). The grid merges the view's sources (viewSources) into `wallpapers`, each source
  // streaming its pages into a buffer of its own (`streams`, store/browseMerge.ts). `loading`: a page on its way; `hasMore`:
  // the merge has more to show or to wait for (the grid's placeholders)
  sources: Source[]; browseOn: string[]; browseOnly: string[] | null; streams: Stream[]; wallpapers: Wallpaper[];
  loading: boolean; query: string; hasMore: boolean; downloads: Record<string, number>;
  // a Workshop download's step in words (WS download-progress `status`; e.g. "click Subscribe in Steam") — per page URL
  downloadStatus: Record<string, string>;
  browseFilter: WorkshopFilter; browseSort: number;
  // the local filters (FilterScope): the WE folder's on Browse, the Library's, a web source's (its Hidden row alone)
  weFilter: WorkshopFilter; libFilter: WorkshopFilter; webFilter: WorkshopFilter;
  // the hidden cards (GET /hidden, WS hidden-changed); hide goes on the backend's Undo stack (the top bar's Undo), unhide doesn't
  hidden: HiddenState; setHidden(h: HiddenState): void;
  // whether the Library and Browse may show their cards: "wait" until /hidden first answers, "failed" once that read was
  // refused by a live backend or took longer than BACKEND_DOWN_MS (both say so, with Retry and Show them all), then "open" for
  // good. Someone may hide a card so that others don't see it: a hidden one never shows because the list is missing, only by
  // showAllCards.
  // Guard: probe-intro intro:hiddenHang, intro:hiddenFail, browse:hiddenHang, browse:hiddenFail
  hiddenGate: "wait" | "failed" | "open"; showAllCards(): void;
  // Retry on those words, and what came of it: tried and failed again (how often and why), or still trying
  retryHidden(): Promise<void>; hiddenRetry: string | null;
  // where the list is while the last read of it said that the file is damaged; null = no such answer (a failure of another
  // kind, no answer, a backend still starting): only a damaged file is offered starting over (components/HiddenUnread.tsx),
  // and it happens only when the user presses it. Guard: probe-intro intro:hiddenDamaged
  hiddenDamaged: string | null; startHiddenOver(): Promise<void>;
  hideCards(scope: HiddenScope, entries: HideEntry[]): Promise<void>;
  unhideCards(scope: HiddenScope, keys: string[], titles: string[]): Promise<void>;
  // the shown Browse source's Hidden row is ✓: Browse shows its hidden cards (no request), not the source's list
  hiddenViewOn(): boolean;
  // what the shown list was read for (its source, search and filter; "" while a switched-to source loads): Browse starts
  // a list read for anything else at its top, and brings a kept scroll offset back only onto the list it was left on
  browseFor: string;
  // the Workshop source's list (api/client.ts WsList): the whole Workshop (null), one creator's items or a scene's presets,
  // its sort, and why a list couldn't be read (Steam unreachable, in its own words) — shown in the grid
  wsList: WsList; wsListSort: WsListSort; wsListNote: { text: string } | null;
  // a Workshop item the Browse sidebar shows though the list doesn't hold it (a preset's base scene: showBrowseItem)
  browseExtra: Wallpaper | null;
  // the Yours rows' sets on the Workshop (views/localSet.ts): the favourites cache as last read (null = not read yet; `ids` =
  // its items' Workshop ids), the library's Workshop items' details (by id; one without any is built from the library), and
  // a local set's own sort, saved apart from the Workshop's (browseFilter.sort keeps its trend period untouched)
  wsFavs: (FavoritesState & { ids: Set<string> }) | null; wsLibDetails: Record<string, Wallpaper>; localSort: LocalSort;
  // library
  libraryItems: LibraryItem[]; libQuery: string; libSort: number; undoDepth: number;
  // a library read has answered: until then an empty `libraryItems` means "not read yet", never "empty" (the welcome waits)
  libraryRead: boolean;
  // why the Library can't show yet, in words: its first read was refused, or no read answered within BACKEND_DOWN_MS; null
  // once one answers. The Library shows it with Retry (`retryLibrary`) and the window's opening leaves onto it
  // (components/Intro.tsx). Guard: probe-intro intro:failed, intro:dead
  libraryError: string | null;
  retryLibrary(): Promise<void>;
  // playlist
  playlist: string[]; playlistSettings: PlaylistSettings; playlistName: string | null; playlistNames: string[];
  playlistRows: Record<string, string>; // a renamed saved playlist's name → its row's key in Load Playlist, kept so the row moves
  // whose bar these are: "all" or a screen's id. The selection's (barTarget), or for the moment its list takes to come, the
  // one shown before it (store/playlistBar.ts)
  barOf: string;
  // steam / workshop
  // usable: what the Workshop controls follow (components/subscribeMode.ts actionBlocked)
  steam: { signedIn: boolean; rejected?: boolean; accountName: string; daysLeft: number | null; mode: string; usable?: boolean; cooldownMs?: number } | null;
  // Steam's cooldown (Helpers/SteamGate.cs: Steam is limiting this connection's community requests): when it ends on this
  // page's clock (0 = none), from the backend's own `cooldownMs` (a `steam-status` read or event, a 429's body), never
  // guessed; `steamCoolEnds` counts the ends, so what the cooldown skipped asks again (components/SteamCooldown.tsx)
  steamCoolUntil: number; steamCoolEnds: number;
  // what is left in words ("12 min", "45 s"), live: one ticker for every notice; the last words stay after the end (a notice
  // fading out keeps them)
  steamCoolLeft: string;
  // a refusal the cooldown answered taught the store its end: true when a cooldown is now known (its notice speaks for it)
  noteSteamRefusal(e: unknown): boolean;
  // WS steam-cooldown: the backend's cooldown started, grew or ended (Helpers/SteamGate.cs Changed)
  steamCooldown(ms: number): void;
  // Browse's list read the cooldown refused (its notice shows over the grid; at its end the read goes again): the first page
  // ("reload") or the next one ("more")
  browseCooled: "reload" | "more" | null;
  qrOpen: boolean; qrPng: string | null;
  // the password sign-in modal (SteamPasswordModal): which step Steam is at (WS steam-login-code), busy while a request /
  // Steam's answer is pending, the inline error. The password itself is never in the store — the modal's own field only.
  pwLogin: { step: "credentials" | "email" | "device" | "confirm"; hint: string | null; retry: boolean; busy: boolean; error: string | null } | null;
  // the Steam to-do (WS steam-todo; null / finished = idle) — components/SteamTodoPanel.tsx
  steamTodo: SteamTodo | null; setSteamTodo(t: SteamTodo | null): void;
  // the library's background operations running now (WS library-ops, GET /library/ops): the top bar's progress line
  libraryOps: LibraryOp[]; setLibraryOps(ops: LibraryOp[]): void;
  // the Browse sidebar's subscription toggle: a Subscribe's step per Workshop id (WS subscribe-progress; gone at its end), and
  // a counter bumped on every event that can change a subscription (the toggle re-reads /workshop/state on it)
  subProgress: Record<string, { value: number; status: string | null }>;
  wsStateTick: number; bumpWsState(): void;
  setSubProgress(id: string, p: { value: number; status: string | null } | null): void;
  subscribeWorkshop(id: string, title: string): Promise<void>;
  unsubscribeWorkshop(id: string, title: string): Promise<void>;
  unsubscribeKeepWorkshop(id: string, title: string): Promise<boolean>; // false: it failed, and said so
  // "Open on Steam": the item's page in the Steam app; its https page in the browser when that couldn't be opened. `watch`
  // "favorite" ("Favourite on Steam"): the backend then watches its favourite state through the Steam app a few minutes
  // (Helpers/SteamFavoriteWatch.cs)
  openOnSteam(workshopId: string, watch?: "favorite"): Promise<void>;
  // shared
  themes: Theme[]; theme: Theme | null; settings: SavedSettings | null; playingPath: string | null;
  // a Play / play-from pressed and its wallpaper not on screen yet: the bar's Play button shows it at once (PlaylistBar)
  playStarting: boolean;
  playStartingOn: string; // …and where: "all" or the screen's id it was pressed for
  // API: why no scene can play here (/current scenesBlocked, WS scenes-blocked), else null: every scene card greys with it
  scenesBlocked: string | null; setScenesBlocked: (r: string | null) => void;
  // API: liascape-player's low-VRAM hold keeps the wallpapers from playing (/current vramHold, WS vram-hold): what the
  // now-playing line says first while it holds ("Paused: low video memory — 345 MB free, needs 4408 MB"), else null
  vramHold: string | null; setVramHold: (m: string | null) => void;
  // the wallpaper is paused by the user (/current.paused, WS pause-changed): the in-app background holds still with it
  wallpaperPaused: boolean; setWallpaperPaused: (p: boolean) => void;
  // statusPlaying: `status` is the persistent now-playing line (refreshPlayingStatus), not a message (setStatus) — the playlist
  // bar's line lets a running library operation show over the first, never over the second (components/BarStatus.tsx). The
  // line is the Library's: another tab's words go beside their control (`notices`, components/Notice.tsx)
  status: string; statusPlaying: boolean; error: string | null;
  // multi-monitor (liascape-player): every screen Liascape has seen and the rules on All (GET /screens, WS screens-changed);
  // null until read
  screens: ScreensView | null;
  // the top bar's screen carousel (components/ScreenCarousel.tsx): "all" or a screen's id. A Library click applies there and
  // the playing ring marks what plays there. Derived (selectionOf) from the screens and `picked`, the user's own choice (kept
  // by the backend), which stays while its screen is unplugged
  selected: string;
  picked: string;
  // what plays per target: "all" (every screen following All) and each screen with its own wallpaper. `playingPath` is
  // always the entry of the selection's target (effectiveTarget; none on All while no screen follows it), so every ring and "Go to playing" follow the selection
  playingBy: Record<string, string | null>;
  select(target: string): void;
  // `read`: a page read's answer, not an event; `playing` false: what plays in it is older than what is known
  setScreens(v: ScreensView, read?: { playing: boolean }): void;
  // the settings popover (components/ScreenPopover.tsx): `id`'s own fields, or the rules on All ("all"), shown at once and
  // saved for that screen; `how`: store/screenEdits.ts
  patchScreen: ReturnType<typeof screenEdits>["edit"];
  // `id` plays the saved playlist `name` as its own, or its own bar's (All's while it has none); its bar shows it.
  // Guard: probe-screens screens:pop:playlist
  playOnScreen(id: string, name: string | null): Promise<void>;
  // a short result shown beside the control it is about, one per slot (components/Notice.tsx); `key` changes with each notify
  notices: Partial<Record<NoticeSlot, { text: string; key: number; error?: boolean; not?: Tab }>>;
  // `ms` 0 holds it until the slot's next notify; `error` reads in --danger; "" clears the slot; `not`: a tab that already
  // says it beside the item or its row
  notify(slot: NoticeSlot, text: string, ms?: number, error?: boolean, not?: Tab): void;
  // what the user must learn on whatever tab is open: the Library's line, and on the others a notice under the screen
  // carousel. `error` (the default): a failure or a stop, held; else a result nothing on those tabs shows.
  // Guard: probe-libops notice:everyTab
  tell(text: string, o?: { error?: boolean; not?: Tab; hold?: boolean }): void;
  // what couldn't be done with an item (a download, a subscribe, an unsubscribe, a removal, a Hide), by failKeyOf: its Browse
  // card and its sidebar say it with a Retry (components/FailedNote.tsx), until it is tried again or dismissed. `failNoted`:
  // the item sidebar's own notice says the same already (a preset without its base), so only the card adds it
  downloadFailed: Record<string, string>; failNoted: Record<string, boolean>;
  failItem(key: string, error: string, retry: () => void, noted?: boolean): void;
  retryFailed(key: string): void; dismissFailed(key: string): void;
  // the unsubscribes asked here reached Steam, or didn't (`why`): WS unsub-progress' end, which names no item
  unsubEnded(why: string | null): void;
  // Browse's failed sources asked again, each for the page that failed (the grid's "Try again")
  retryBrowse(): void;
  // the import dialog (components/ImportDialog.tsx): what it scans (picked or dropped paths) and whether the folder is
  // offered as watched from the start (Settings' "Add folder"); `link` (a string, maybe "") = an import from a link instead,
  // that text in its field; null = closed. A new object = a new scan.
  importAt: { paths: string[]; watch: boolean; link?: string } | null;
  // the item sidebar (WE-style): the focused Library item's path / Browse
  // item's page URL, null = closed. In the store so the playlist bar (and Browse's "Show in Library") can focus an item and
  // a tab switch keeps it; the sidebars resolve the item from the live lists (a library-item-changed updates it in place).
  libFocus: string | null; browseFocus: string | null;
  // bumped by pickLib: views/Library.tsx replaces its own selection (local state) with the picked card when it changes
  libPick: number;
  // the Library's welcome (components/Welcome.tsx) asked for from Settings while the library has wallpapers: it shows in the
  // grid's place until closed. An empty library shows it whatever this says. For the session only.
  welcomeOpen: boolean;
  // a tab asked for from outside App (the welcome's choices, a tip's link): App.tsx switches to `tab` when `n` changes, and
  // Settings brings its section `at` (`data-section`) into view
  nav: { tab: "browse" | "library" | "settings"; at?: string; n: number } | null;
  // the sidebar picture's preview switch (GIF / Video / YouTube / the still): the last pick per sidebar, for the session — the
  // next item opens on it when it has one (components/SidePanel.tsx SideMedia)
  previewPref: { library: PreviewKind | null; browse: PreviewKind | null };
  // PERF/FREEZE: false when the window is hidden OR unfocused (you fullscreened another app over it).
  // On X11 an occluded window often never fires visibilitychange, so Chromium keeps decoding all the
  // autoplay gifs for hours → ThreadPool decode backlog saturates → main thread stalls (futex_wait) →
  // frozen UI on return. Gating gif mounts on this unmounts them when backgrounded → no decode drain.
  appActive: boolean;

  init(): Promise<void>;
  // `fresh`: a new pass, never joining one on its way (Retry: a read of that pass may never answer)
  resync(fresh?: boolean): Promise<boolean>;
  // browse
  setQuery(q: string): void; reload(o?: { recent?: boolean; fresh?: (x: Source) => boolean }): Promise<void>; loadMore(): Promise<void>;
  // the Sources section: a source's tick, a click on its name (only it; the same click again brings the ticks back), a
  // failed source asked again (its warning), every source the cooldown refused asked again (at its end)
  tickSource(name: string, on: boolean): void; tickAll(): void; onlySource(name: string, back?: boolean): void; retrySources(indexes: number[]): void; retryCooled(): void;
  // the shown sources ticked (in their order); the ones the grid shows: the ticked, or the Workshop alone while one of its
  // own views shows (a Yours row's set, a creator's or a scene's list: workshopMode says which, in words)
  tickedSources(): Source[]; viewSources(): Source[]; workshopMode(): string | null;
  // shows a Workshop list on the Workshop source (switching to it); null = the whole Workshop
  setWsList(l: WsList): void; setWsListSort(s: WsListSort): void;
  setBrowseFilter(p: Partial<WorkshopFilter>): void; isWorkshop(): boolean; setBrowseSort(i: number): void;
  // the Yours rows' states on the Workshop (Favourites none while it can't be used: favoritesUsable); a local set shows (a ✓
  // on the Workshop source): Browse then sends no /browse
  setModes(): SetModes; localSetOn(): boolean;
  // one read of the favourites at a time (a call meanwhile shares it, or reads once more after it); the library's Workshop
  // items' details not held yet, in one ask
  loadFavorites(sync: "none" | "open" | "check"): Promise<void>; loadLibDetails(): Promise<void>; setLocalSort(v: string): void;
  // WS workshop-favorites: the backend's favourites are at `version` now
  favoritesChanged(version: number): void;
  // the Browse filter column's own scope (its shared rows: Hidden), null while no source is shown (no column)
  browseScope(): FilterScope | null;
  // the filter column (components/WorkshopFilterColumn.tsx), per scope: one tag's state (include / exclude / off), the
  // All / Any switches, all off; which groups are collapsed (remembered, shared)
  setTagState(tag: string, st: TagState, scope?: FilterScope): void; clearTags(scope?: FilterScope): void;
  setFilterIn(scope: FilterScope, p: Partial<WorkshopFilter>): void;
  // the filter panel, per page: docked, closed is remembered (filterColHidden / libFilterColHidden); as a drawer (a narrow
  // window) it starts closed (filterDrawer = the page whose drawer is open). The right-hand side holds one panel at a time:
  // opening the filters closes the page's item sidebar, focusing an item (focusLib / focusBrowse) closes its filters.
  filterColHidden: boolean; libFilterColHidden: boolean; filterDrawer: FilterPage | null;
  setFiltersOpen(page: FilterPage, open: boolean): void;
  filterCollapsed: string[]; toggleFilterGroup(id: string): void;
  // the Library sidebar's "Scene properties" folded: one remembered choice for every scene, never per item (ScenePropsEditor)
  scenePropsFolded: boolean; setScenePropsFolded(v: boolean): void;
  // oneOff: a Workshop item's "Download without subscribing" (the item sidebar's Subscribe buttons' right-click menu, components/ItemSide.tsx)
  download(source: number, w: Wallpaper, apply: boolean, oneOff?: boolean): Promise<void>;
  redownload(item: LibraryItem): Promise<void>;
  cancelDownload(id: string): void;
  setDownload(id: string, v: number, status?: string, cooldownMs?: number): void;
  stop(): Promise<void>; resetAllSettings(): void;
  addManyToPlaylist(paths: string[]): void; removeManyFromPlaylist(paths: string[]): void;
  setError(e: string): void; dismissError(): void;
  // library
  loadLibrary(): Promise<void>;
  // `browse`: asked on Browse (its card says why an item can't play)
  applyItem(path: string, browse?: boolean, on?: string): Promise<void>; // `on`: the screen ("all" or an id), else the selected one
  // `unsaved`: its save is still to go out, through saveItem
  patchLibraryItem(path: string, partial: Partial<LibraryItem>, unsaved?: boolean): void;
  // a save of what patchLibraryItem changed; a refused one reads the library again, so the page shows what holds
  saveItem<T>(path: string, save: Promise<T>): Promise<T>;
  // the item sidebar's "Set per screen" / "Same everywhere"; throws when it couldn't be saved. Guard: probe-screens screens:item:*
  setPerScreen(path: string, on: boolean): Promise<void>;
  itemChangedByBackend(path: string, partial: Partial<LibraryItem>): void;
  trashItems(items: LibraryItem[]): Promise<LibraryItem[]>; // the ones that went
  undo(): Promise<void>;
  restoreTrashed(ids: TrashId[], playlists: string[]): ReturnType<typeof api.restoreTrashed>; // deleted wallpapers and saved playlists picked in Settings → Housekeeping
  setLibQuery(q: string): void; setLibSort(i: number): void;
  // playlist
  inPlaylist(path: string): boolean; toggleInPlaylist(path: string): void; removeFromPlaylist(path: string): void;
  // whose bar the carousel's selection shows: a screen's own, "all" for All and for a screen following it
  barTarget(): string;
  syncPlaylist(): Promise<void>; reorderPlaylist(from: number, to: number): void; playPlaylist(): Promise<void>; playFrom(index: number): Promise<void>;
  setPlaylistSettings(p: Partial<PlaylistSettings>): void;
  savePlaylistAs(name: string): Promise<void>; loadNamedPlaylist(name: string): Promise<void>;
  deletePlaylist(name: string): Promise<void>; renamePlaylist(name: string, newName: string): Promise<void>;
  // settings
  setSetting(key: SettingKey, value: unknown): void; mergeSettings(p: SavedSettings): void;
  // the one-time tips (components/Tip.tsx): `seeTip` remembers one as seen (settings `seenTips`), `showTipsAgain` forgets them all
  seeTip(id: string): void; showTipsAgain(): void;
  showWelcome(open: boolean): void; navigate(tab: "browse" | "library" | "settings", at?: string): void;
  clearLibrary(): Promise<void>; clearCache(ids: string[]): Promise<{ categories: CacheCleared[]; freedBytes: number; count: number } | null>;
  openImport(paths: string[], watch?: boolean): void; closeImport(): void;
  // an import from a link (components/ImportDialog.tsx): the dialog on that link; the import itself, its progress in
  // `downloads[target.id]` like a Browse card's. Its end: the status line; a failure, the dialog's own note while `req` is
  // still the one it shows (the error back), else the error modal
  openLink(url?: string): void; importLink(url: string, target: LinkTarget, req: State["importAt"]): Promise<string | null>;
  // steam / workshop
  loadSteam(): Promise<void>; startQr(): Promise<void>; cancelQr(): Promise<void>; signoutSteam(): Promise<void>;
  deleteFromSource(items: LibraryItem[]): Promise<void>;
  setQrPng(png: string): void; onSignedIn(s: State["steam"]): void;
  openPwLogin(): void; startPwLogin(username: string, password: string): Promise<void>; submitPwCode(code: string): Promise<void>;
  cancelPwLogin(): Promise<void>; onPwCode(p: { kind: "email" | "device" | "confirm"; hint: string | null; retry: boolean }): void;
  onPwError(message: string): void;
  openExternal(body: { path?: string; url?: string; reveal?: boolean; isScene?: boolean; workshopId?: string | null; copiedSceneDir?: string | null }): void;
  focusLib(path: string | null): void; pickLib(path: string): void; focusBrowse(pageUrl: string | null): void; showBrowseItem(w: Wallpaper): void;
  setPreviewPref(side: "library" | "browse", k: PreviewKind): void;
  // shared
  applyTheme(name: string): void; setPlaying(p: string | null, screen?: string): void; setStatus(s: string, timed?: boolean, hold?: boolean): void; setTodoStatus(s: string): void;
  refreshPlayingStatus(): void;
}

let searchTimer: ReturnType<typeof setTimeout>;
let filterTimer: ReturnType<typeof setTimeout>;
let settingsTimer: ReturnType<typeof setTimeout>;
// The maximum play time is 0 (off) or at least the minimum (player-adapter.md § Rotation): an edit of the minimum, the
// maximum or "Switch when video ends" (which makes the interval the minimum) raises a set maximum to the minimum, at
// once and on screen; it follows the minimum up, never back down. The backend stores the same (AppSettings.RotationMax).
// Guard: probe-settings playtime:*
const maxOverMin = (advance: boolean, min: number, max: number) => (advance && max > 0 && max < min ? min : max);
let statusTimer: ReturnType<typeof setTimeout>;
let pickTimer: ReturnType<typeof setTimeout> | undefined;
let pickedRead = false; // the selection kept in screens.json taken once, at the first read of the screens
const failRetry: Record<string, () => void> = {}; // what a failed item's Retry repeats: the action that failed
// the unsubscribes this page asked for, by Workshop id, until Steam has them; `due`: the end of the Undo window they wait out
const unsubAsked = new Map<string, { title: string; due: number; retry: () => void }>();
const linkImports = new Map<string, State["importAt"]>(); // the link imports running, by download id, with the dialog each came from
const noticeTimers: Partial<Record<NoticeSlot, ReturnType<typeof setTimeout>>> = {};
let noticeKey = 0;
let statusHeldUntil = 0;
let todoWords: string | null = null; // the message setTodoStatus said last
// a settings edit whose debounced save hasn't fired yet: a resync keeps the local copy (that save is on its way; the playlist
// bar's edits: store/playlistBar.ts)
let settingsSavePending = false;
let resyncing: Promise<boolean> | null = null;
let resyncAgain = false;
// each page's running download, redownload or link import, one at a time: what its Cancel stops, the screen its own request
// plays it on, the screens an apply was asked for since it started (last ask last) and what those asks were told, the preset in
// the library whose base scene it waits for (`baseIn`), and how it ended (in the library, why it failed, or null: cancelled or skipped)
type DlEnd = { path: string; title: string } | { why: string } | null;
interface DlRun { ctrl: AbortController; on?: string; applyTo: string[]; said?: string; baseOf?: string; ended: Promise<DlEnd>; end(e: DlEnd): void }
const dlRuns: Record<string, DlRun> = {};
const newRun = (): DlRun => {
  let end: DlRun["end"] = () => {};
  const ended = new Promise<DlEnd>((ok) => { end = ok; });
  return { ctrl: new AbortController(), applyTo: [], ended, end };
};
// an apply asked for while it runs: on the screen it names, once it is in, and said so on every tab (a card shows its progress,
// not that it will play). Guard: probe-libops browse:dlThenApply, browse:redownload
function applyAfter(get: () => State, run: DlRun, on: string, title: string) {
  if (run.applyTo.length || run.on !== on) run.applyTo = [...run.applyTo.filter((x) => x !== on), on];
  run.said = `Plays once it's downloaded: ${title}`;
  get().tell(run.said, { error: false });
}
// it won't play after all (cancelled, failed, skipped): the words go, unless newer ones took their place
function unsayApply(get: () => State, run: DlRun) {
  if (!run.said) return;
  if (get().status === run.said) get().refreshPlayingStatus();
  if (get().notices.screens?.text === run.said) get().notify("screens", "");
}
// a preset asked to play meanwhile waits for its base scene too, as "Download and apply" does: under way on its card until then,
// so its Cancel ends the wait. The backend's answer, not a library read, says it can play now: one may be older than the base,
// one that first lists the preset too. False: deleted meanwhile. Guard: probe-libops browse:dlThenApply:base, browse:dlThenApply:baseRead
async function baseIn(get: () => State, id: string, run: DlRun, path: string): Promise<boolean> {
  const it = get().libraryItems.find((i) => i.videoPath === path);
  if (!run.applyTo.length || (it && !it.presetReason)) return true;
  run.baseOf = path;
  try {
    const r = await api.libraryPresetBase(path, id, run.ctrl.signal);
    if (r.inLibrary) get().itemChangedByBackend(path, { presetReason: r.reason });
    return !!r.inLibrary;
  } catch { return true; } // cancelled: no apply is left; not answered: the apply says why it can't
}
// It is over: off its card first, so an ask from here on is one of its own; then the applies that waited for it
async function endRun(get: () => State, set: (p: Partial<State>) => void, id: string, run: DlRun, e: DlEnd) {
  run.end(e);
  const path = e && "path" in e && await baseIn(get, id, run, e.path) ? e.path : null;
  delete dlRuns[id];
  const d = { ...get().downloads }; delete d[id];
  const st = { ...get().downloadStatus }; delete st[id];
  set({ downloads: d, downloadStatus: st });
  if (path === null) { unsayApply(get, run); return; }
  for (const on of run.applyTo) await get().applyItem(path, true, on);
}

// Reset-to-defaults for the playback/mpv fields.
// Mirrors AppSettings defaults (the user-editable subset — NOT daemon-owned fields like lastSession
// or steam tokens). Used for the per-setting reset icon + "Clear settings". workshopFolder is
// environment-derived so it's intentionally omitted (no fixed default to reset to).
const DEFAULTS = {
  noAudio: false, disableCache: false, settingsLevel: "standard", videoFpsCap: 0, liveWallpaperBehindAllTabs: false,
  debugMode: false, debugOverlay: true, stayPausedWhenSwitching: false, replaceDirectWithWorkshop: false, volume: 100, speed: 1, normalizeAudio: false, normalizeTargetLufs: -14,
  globalSwitchWhenVideoEnds: true, globalIntervalSeconds: 0, globalMaxPlaySeconds: 0, autoAddLibraryToPlaylist: false,
  globalSeparateSceneTiming: true, globalSwitchScenesAfterSeconds: 1800,
  globalTransitionEnabled: false, globalTransitionEffectIds: [], globalTransitionDurationMs: 600, globalTransitionDurationMaxMs: 0, globalTransitionShuffle: true, transitionMethod: "reveal",
  autoMute: false, autoMuteOnlyIfMprisActive: false, autoMuteDelayMs: 500, autoUnmuteDelayMs: 2000, autoMuteMinLevelDb: -70,
  hwDec: "auto", videoScale: "fill", demuxerMaxMib: 20, demuxerMaxBackMib: 5,
  autoThrottleScenes: true, sceneSpareWorker: true, limitVramPerScene: false, sceneVramLimitMib: 2048, sceneVramStopShows: "last_frame", vramLowMode: "stop",
  thumbnailAspect: "1:1", cardSize: "Medium", previewOnHover: ["gif", "video", "image"], previewNotHovered: ["image", "gif", "video"], videoPreviewQuality: "mid", gifPreviewsAsVideo: false, glows: true, textShadow: false, morphs: true,
  switcherBackground: "blur", switcherBlurPx: 30, switcherDim: 60,
  copyFilesInsteadOfSymlinking: false, allowScenes: false, autoAddWeWallpapersToLibrary: true, sceneFps: 15,
  workshopDownloadMode: "steamapp",
  theme: "Catppuccin Mocha",
  // pause when covered, the playlist start, while parked
  pauseWhenCovered: "maximized", globalPlaylistStart: "start_over", rotateWhileParked: true,
  startWithDesktop: false, showTrayIcon: true, volumeKeyTarget: "auto",
} satisfies SavedSettings;
export type DefaultedKey = keyof typeof DEFAULTS;
export const SETTINGS_DEFAULTS: SavedSettings = DEFAULTS;

// `wallpaper-changed` events seen so far (setPlaying), in all and per target. A Play's reply can come before or after the
// event of what it started, and another screen's rotation says nothing about it.
let playingEvents = 0;
const eventsOn: Record<string, number> = {};
const eventsFor = (target: string) => (eventsOn[target] ?? 0) + (eventsOn[""] ?? 0); // "": what stopped every screen
// A /current answer is applied only while it's the newest one asked and no `wallpaper-changed` landed since it was asked: one
// made before the player started B (/current names B only from then) must not replace the event that said B, nor a newer
// answer. Guard: matrix load:afterApply:staleReply
let currentAsks = 0;
// `vram-hold` events seen so far (setVramHold): an answer's vramHold is applied only if none landed since it was asked, so an
// answer read before the hold took (or let go) never undoes the event that said so
let holdEvents = 0;
// `screens-changed` events seen so far: a page's /screens read is applied only if none landed since it was asked, nor an answer
// asked for after it (a resync's, while this one was still on its way)
let screensEvents = 0, screensAsks = 0, screensShown = 0;
function askScreens() {
  const ev = screensEvents, ask = ++screensAsks;
  // `take`: whether to apply it now, which makes it the newest shown
  return { reply: api.screens(), take: () => { const ok = ev === screensEvents && ask > screensShown; if (ok) screensShown = ask; return ok; } };
}
// what plays, as the newest pass of reads shows it: done once it is shown, or its reads failed
let playingRead: Promise<void> = Promise.resolve();
// `steam-todo` events seen so far: a /steam-todo read is applied only if none landed since it was asked. An older one would end
// a step that began meanwhile, or bring back one that ended. Guard: probe-steam steam:todoStale
let todoEvents = 0;
// applies asked so far: only the newest one's reply sets the screens here, an older one's would undo it (its events still land)
let applies = 0;
function askCurrent() {
  const ev = playingEvents, ask = ++currentAsks, hold = holdEvents;
  return { reply: api.current(), fresh: () => ev === playingEvents && ask === currentAsks, newest: () => ask === currentAsks, holdFresh: () => hold === holdEvents };
}
// The press shows at once, before anything is asked (the bar's Play turns to "Starting"), and holds until the next
// `wallpaper-changed` of the screen it was pressed for: the player's `program.current` once B is on screen, or the backend's
// word that the Play switches nothing (Player/LiascapePlayerProgram.cs LoadNow: a resume of what plays, a load that failed).
// A refusal in the reply ends it; PLAY_HOLD_MS is the backstop for an event that never comes (a scene may load for up to 50 s before the player gives
// up on it). A Play up in ~0.1 s still shows its state for PLAY_MIN_MS: the faces' roll ends before it turns back.
// Guard: probe-plbar bar:playPress, bar:playResume
const PLAY_HOLD_MS = 60_000, PLAY_MIN_MS = 400;
let playHold: ReturnType<typeof setTimeout> | undefined, playAt = 0, playGen = 0;
function playStarting(set: (p: Partial<State>) => void, on: boolean) {
  clearTimeout(playHold);
  const end = () => set({ playStarting: false });
  if (on) { playAt = performance.now(); set({ playStarting: true }); playHold = setTimeout(end, PLAY_HOLD_MS); }
  else if (performance.now() - playAt >= PLAY_MIN_MS) end();
  else playHold = setTimeout(end, PLAY_MIN_MS - (performance.now() - playAt));
}
// What each target was given last: a playlist picked for a screen is read before it plays, and something asked for that screen (or
// for All) meanwhile is newer, so the playlist gives up. → whether it is still the newest. Guard: probe-screens screens:pop:lateList
let askedN = 0;
const askedOn: Record<string, number> = {};
function askedFor(target: string) {
  const n = askedOn[target] = ++askedN;
  return () => askedOn[target] === n && (askedOn.all ?? 0) <= n;
}
// why a screen's settings, or a Play from them, didn't go through: in them while they are open, else where every failure is said
// (they close at a click beside them, often before the answer). Guard: probe-screens screens:pop:lateFailure
let screenPopOpen = false;
export function screenPopShown(on: boolean) { screenPopOpen = on; }
function sayOnScreen(why: string) {
  if (screenPopOpen) useStore.getState().notify("screen", why, 6000, true); else useStore.getState().tell(why);
}
// `target`: "all" or a screen's id; most recent wins, as for an apply. Guard: probe-screens screens:bar:own
async function startPlay(get: () => State, set: (p: Partial<State>) => void, target: string, post: () => Promise<{ message: string }>, refused = (said: string) => get().setStatus(said)) {
  const covers = edits.taking(target);
  askedFor(target);
  set({ playStartingOn: target }); playStarting(set, true);
  const seen = eventsFor(target), gen = ++playGen, mine = ++applies;
  // what the screen was given before this is saved before it: a return to All answered after the Play would end it (on All, any
  // screen's: they all come back). Guard: probe-screens screens:pop:followAll
  const r = await edits.saved(target).then(post).catch((e: unknown) => ({ message: e instanceof Error ? e.message : String(e) }));
  if (r.message) { // refused (or not reached), with why; a newer press keeps its own state
    if (gen === playGen) playStarting(set, false);
    refused(r.message); return;
  }
  covers();
  set({ screens: unheld(get().screens, target) }); // also when a newer apply is on its way (tookOver waits for that one)
  if (mine === applies) tookOver(get, set, target);
  await markPlayingAfterPlay(get, set, target, seen);
}
// Most recent wins, at once here (the backend's screens-changed says the same a moment later): a screen that got something is
// on its own, something on All brings every screen back to it
function tookOver(get: () => State, set: (p: Partial<State>) => void, target: string, by = get().playingBy) {
  const sv = unheld(get().screens, target);
  const screens = sv && { ...sv, screens: sv.screens.map((x) => target === "all" ? { ...x, follows: true } : x.id === target ? { ...x, follows: false } : x) };
  set({ screens, ...playingPatch({ screens, picked: get().picked }, by) });
}
// a Play or an apply ends toggle-loop-current's hold where it lands (PlayerProgram.Load, End); on All, every screen's: they come back
const unheld = (v: ScreensView | null, target: string) => v && { ...v, allLooping: target !== "all" && v.allLooping,
  screens: v.screens.map((x) => (x.looping && (target === "all" || x.id === target) ? { ...x, looping: false } : x)) };
// After a Play / play-from: the UI never guesses what plays (under Shuffle it's the player's pick, not item 1; under Resume it
// may be what already plays). The player's `program.current` → `wallpaper-changed` says, when B starts; if none came yet, ask
// /current for the Play that switches nothing — unless the event lands meanwhile: it is newer than this answer can be.
async function markPlayingAfterPlay(get: () => State, set: (p: Partial<State>) => void, target: string, seen: number) {
  if (eventsFor(target) === seen) {
    const q = askCurrent();
    const cur = await q.reply.catch(() => null), path = cur && byTarget(cur)[target];
    if (eventsFor(target) === seen && q.newest() && path) set(playingPatch(get(), { ...get().playingBy, [target]: path }));
  }
  get().refreshPlayingStatus(); // persistent now-playing line
}

let browseGen = 0; // the Browse list's generation (reload: every page of an older one is dropped)
// the stream a reload's pages come on: dropped (its fetch aborted) by the next reload
let browseAbort: AbortController | null = null;
// the merge's sort: Popular while the Workshop's sort is its trend (the one sort menu: App.tsx), else Newest
// alone, a source keeps the order it answered in: its own sort (the Workshop's Top Rated), which a merge by date would undo.
// Guard: probe-steam browse:ownOrder
const mergeModeOf = (f: WorkshopFilter, alone = false): MergeMode => (f.sort === "trend" || alone ? "popular" : "newest");
const sortOf = (f: WorkshopFilter): BrowseSort => ({ kind: f.sort === "trend" ? "popular" : "newest", days: f.trendDays });
// the Workshop's filter as sent: beside other sources its sort is the merged one's (Popular · period or Newest), alone any of its own
const wsWireFilter = (s: State, alone: boolean): WorkshopFilter => {
  const f = wireFilter(s.browseFilter);
  return alone || f.sort === "trend" || f.sort === "mostrecent" ? f : { ...f, sort: "mostrecent" };
};
// what a Browse request asks for (its sources, search, filter, list and sort): `browseFor` is the one the shown list answers, so
// a view can tell an answer to what is asked now from one a failed or pending request left behind (views/Browse.tsx's empty note)
export function browseRequestKey(s: State): string {
  const view = s.viewSources();
  const list = wireList(s);
  const filter = view.some((x) => x.supportsTagFilter) ? wsWireFilter(s, view.length === 1) : undefined;
  return JSON.stringify([view.map((x) => x.index), list ? "" : s.query, filter ?? null, list ?? null, mergeModeOf(s.browseFilter), s.browseFilter.trendDays]);
}
// What each source answered lately, so a search's way back (the search box emptied), a search made again and a source ticked
// again show at once instead of asking again (Steam: 0.8–1.8 s to its list): each source's pages as they came (the next
// page's number, whether more come) by what it was asked (its source, search, filter, list and sort, plus scene support: the
// backend's answer depends on it), RECENT_LISTS of them for RECENT_MS from their first page's answer. Only a search's own
// reload and a tick read them: a refresh, a filter, a sort, a list or a Yours row asks again as before. The local Wallpaper
// Engine folder isn't kept: its list changes as downloads land, and it answers from the disk. Guard: probe-steam browse:recent
const RECENT_LISTS = 24, RECENT_MS = 5 * 60_000;
type RecentList = { at: number; items: Wallpaper[]; page: number; hasMore: boolean };
const recentLists = new Map<string, RecentList>();
// the Workshop's own changes (its filter, its list, a Yours row's set) ask only it again: reload `fresh`
const ownsWorkshop = (x: Source) => !!x.supportsTagFilter;
function recentKey(s: State, src: Source): string | null {
  if (src.supportsLocalFilter) return null;
  const list = src.supportsTagFilter ? wireList(s) : undefined;
  const view = s.viewSources();
  const filter = src.supportsTagFilter ? wsWireFilter(s, view.length === 1) : null;
  // the sort is a source's only when it sorts on its own side (Wallhaven, the Workshop); the merge orders the rest
  const sort = src.supportsPopular || src.supportsTagFilter ? sortOf(s.browseFilter) : null;
  return JSON.stringify([src.index, list ? "" : s.query, filter, list ?? null, sort, s.settings?.allowScenes ? 1 : 0]);
}
function recentOf(key: string | null): RecentList | null {
  const r = key ? recentLists.get(key) : undefined;
  if (!r) return null;
  if (Date.now() - r.at > RECENT_MS) { recentLists.delete(key!); return null; }
  return r;
}
function keepRecent(key: string | null, r: RecentList) {
  if (!key) return;
  recentLists.delete(key); recentLists.set(key, r); // the newest last: the oldest goes first
  while (recentLists.size > RECENT_LISTS) recentLists.delete(recentLists.keys().next().value!);
}
// the view's sources by index, for a line's source
const sourceAt = (s: State, i: number) => s.sources.find((x) => x.index === i);
// the source a card downloads from: its own, else the Workshop for a Workshop item no source answered (a favourite, a preset's
// base made from what Steam said). Guard: probe-steam yours:download
export const sourceOf = (s: Pick<State, "sources">, w: Wallpaper | null) => w?.src ?? (w?.workshopId ? s.sources.find((x) => x.supportsTagFilter)?.index : undefined) ?? -1;
const NO_KEYS: ReadonlySet<string> = new Set();
// the reload whose first cards replace the list shown (kept until then); and what this generation's pages were asked for
// (browseRequestKey): browseFor once its cards show, and the only ask it may send more pages for (askPages)
let replaceGen = 0, forGen: { gen: number; asked: string } | null = null;
// the grid the merge adds to: none while a reload's cards are still to replace the one shown, whose cards may come again
const mergedGrid = (st: State) => (replaceGen === browseGen ? NO_ITEMS : st.wallpapers);
// the merge whose empty grid waits for its first answers (drainNow)
let firstGen = 0;
// Browse's cards on screen now, and all that have been since the list came (views/Browse.tsx's observer)
const onScreen = new Set<string>();
let seen = new Set<string>();
export function sawCard(url: string, on: boolean) {
  if (on) { onScreen.add(url); seen.add(url); } else onScreen.delete(url);
}
// hands over what the observer has seen but not told yet: its callback is a task of its own, and an answer landing in the frame
// that first showed the cards came before it. Guard: probe-filters src:first
let tellSeen = () => {};
export const onTellSeen = (f: () => void) => { tellSeen = f; };
// The grid's list as Browse last painted it (null: none yet; undefined: Browse isn't open), and what waits for the next. A late
// page that lands between the grid's change and its paint waits for the paint: placed at once, it sent cards nobody had seen yet
// gliding across the view, the observer counted those, and the next late source waited for another's page. Guard: probe-filters src:first
let painted: readonly Wallpaper[] | null | undefined, afterPaint: (() => void)[] = [];
export function gridPainted(list: readonly Wallpaper[] | null | undefined) {
  painted = list;
  const run = afterPaint; afterPaint = [];
  for (const f of run) f();
}
// A late source's page (`streams` holds it) merges into the grid after its last card that has been on screen: no card the user
// saw moves. Guard: probe-filters src:first
function joinLate(streams: Stream[], src: number) {
  tellSeen();
  const st = useStore.getState(), grid = st.wallpapers;
  const head = grid.slice(0, grid.findLastIndex((w) => seen.has(w.pageUrl)) + 1);
  const free = unplaced(streams, grid.slice(head.length)), from = frontier(free);
  const set = (l: Stream[], late: boolean) => l.map((x) => (x.src === src ? { ...x, late, base: Math.max(0, from * x.size - x.shown) } : x));
  // the sources whose next page its cards would wait for, so skipped, late in their turn: that page merges in below what has
  // been seen, as this one does. Either none of its cards could be placed, or every card has been on screen and the page is on
  // its way: like an empty grid, there is nothing new to look at meanwhile. Guard: probe-filters src:first
  const skip = new Set<number>(), had = free.find((x) => x.src === src)!.shown;
  const place = () => drain(set(free, false).map((x) => (skip.has(x.src) ? { ...x, late: true } : x)), mergeModeOf(st.browseFilter, streams.length === 1), new Set(head.map((w) => w.pageUrl)));
  let r = place();
  for (;;) {
    const me = r.streams.find((x) => x.src === src)!;
    const wait = !me.buf.length ? [] : me.shown === had ? holding(r.streams) : head.length === grid.length && !skip.size ? holding(r.streams).filter((x) => x.loading) : [];
    if (!wait.length) break;
    for (const x of wait) skip.add(x.src);
    r = place();
  }
  // a short page the merge stops after, waiting for its next: the grid would shrink meanwhile, so that one is asked first
  const short = head.length + r.out.length < grid.length && r.streams.find((x) => x.src === src && !x.buf.length && x.hasMore);
  useStore.setState(short ? { streams: set(streams, true) } : { streams: r.streams, wallpapers: [...head, ...r.out] });
  // a skipped source's page not on its way yet is asked now: the sooner it lands, the more of the grid is still to be merged
  const ask = short ? [short] : r.streams.filter((x) => skip.has(x.src) && !x.loading);
  askPages(browseGen, ask.map((x) => ({ source: x.src, page: x.page + 1 })));
  if (!short) drainNow();
}
// Place what the streams can give at the grid's end (store/browseMerge.ts drain), and the grid's loading / placeholders. A list
// kept until its replacement comes keeps its placeholders too (hasMore changes only with the cards): new ones under a short
// list bring the scrollbar, which narrows the grid and resizes the cards still shown. Guard: probe-presence browse:filter (its
// motion-off cell)
function drainNow() {
  const st = useStore.getState();
  const mode = mergeModeOf(st.browseFilter, st.streams.length === 1);
  const replace = replaceGen === browseGen, shownKept = st.wallpapers.length > 0;
  const shown = mergedGrid(st);
  // a list still shown waits for every source's first page (or HOLD_MS): with one missing the merge can place a card or two,
  // and the grid would shrink to them until it came. Guard: probe-filters src:merge
  if (replace && st.wallpapers.length && st.streams.some((x) => x.loading && !x.slow && x.page === 0)) { useStore.setState({ loading: true }); return; }
  // nothing shown: FIRST_MS from the first answer, then without the rest. Guard: probe-filters src:first
  if (!st.wallpapers.length && st.streams.some((x) => x.buf.length) && st.streams.some((x) => x.loading && !x.slow && !x.late && x.page === 0)) {
    const gen = browseGen;
    if (firstGen !== gen) setTimeout(() => {
      if (gen !== browseGen) return;
      useStore.setState({ streams: useStore.getState().streams.map((x) => (x.loading && x.page === 0 ? { ...x, late: true } : x)) });
      drainNow();
    }, FIRST_MS);
    firstGen = gen;
    useStore.setState({ loading: true });
    return;
  }
  const { out, streams } = drain(st.streams, mode, new Set(shown.map((w) => w.pageUrl)));
  // a Refresh of a short list: a source's only page is placed, and the others' cards wait for its next page to say there is no
  // more. Those pages are asked now and the list shown waits for them (or HOLD_MS), or cards would leave and come back.
  // Guard: probe-filters src:merge, text:srcCount
  const short = replace && st.wallpapers.length && forGen?.asked === st.browseFor ? stoppedShort(streams, out.length) : [];
  if (short.length) {
    useStore.setState({ loading: true });
    askPages(browseGen, short.filter((x) => !x.loading).map((x) => ({ source: x.src, page: x.page + 1 })));
    return;
  }
  const settled = !streams.some((x) => x.loading);
  const p: Partial<State> = { streams, loading: !settled, hasMore: pending(streams) };
  // every source failed at its first page and the list shown answers this same ask (a Refresh): its cards stay, still to be
  // replaced, so Try again, a row's warning or the cooldown's end swaps them. Another ask's cards never pose as the answer.
  // Guard: probe-filters src:fail, probe-steam cool:browse
  const keep = replace && st.wallpapers.length > 0 && forGen?.asked === st.browseFor && streams.length > 0 && streams.every((x) => x.error && x.page === 0);
  // the first cards of a new merge replace the list kept until then; a merge that placed none yet keeps it unless every
  // source has answered (nothing to show is its answer)
  if (out.length || (replace && settled && !keep)) { p.wallpapers = replace ? out : [...shown, ...out]; if (replace) { replaceGen = 0; seen = new Set(onScreen); } }
  if (replaceGen === browseGen && shownKept && !settled) delete p.hasMore;
  if (forGen?.gen === browseGen && replaceGen !== browseGen) p.browseFor = forGen.asked;
  useStore.setState(p);
  if (settled) sayFailed();
}
// Nothing more can come because every source failed: the grid says why, with "Try again" (components/GridMsg.tsx), where the
// cards would be or at their end; with one source left its row's warning says it alone. Steam's cooldown has its own notice,
// a Workshop list's first page its own words (wsListNote). Guard: probe-libops notice:browseGrid, notice:browseMore,
// probe-filters src:fail
function sayFailed() {
  const st = useStore.getState(), down = st.streams.filter((x) => x.error && !x.cooled);
  if (!down.length || !st.streams.every((x) => x.error) || (wireList(st) && down.every((x) => x.page === 0))) return;
  st.notify("browse:grid", down.length === 1 && st.streams.length === 1 ? down[0].error!
    : `Couldn't reach ${down.map((x) => sourceAt(st, x.src)?.name).filter(Boolean).join(", ")}.`, 0, true);
}
// the Sources section's ticks changed by the user
function setTicks(browseOn: string[]) {
  nextListGen();
  useStore.setState({ browseOn, browseOnly: null, browseFocus: null });
  LS.set("browseOn", browseOn); LS.set("browseOnly", null);
  void useStore.getState().reload({ recent: true });
}
// Ask these sources' pages in one stream (api browseMany); each line lands on its own (onLine). A source still on its way
// HOLD_MS after the ask is skipped by the merge as slow until its page lands. Guard: probe-filters src:slow
// A generation's pages all answer the ask it began with: in a search's typing pause, or a filter's, nothing more is asked (a late
// page's next, a Retry). The page would be the new search's, put into the old list, and the reload at the pause's end asks for
// all of it anyway. Guard: probe-filters src:typing
function askPages(gen: number, asks: { source: number; page: number }[]) {
  if (!asks.length || gen !== browseGen) return;
  const st = useStore.getState();
  if (browseRequestKey(st) !== forGen?.asked) return;
  st.notify("browse:grid", ""); // asked again: the last failure's reason goes
  const view = st.viewSources(), list = wireList(st);
  const ws = view.some((x) => x.supportsTagFilter) ? wsWireFilter(st, view.length === 1) : undefined;
  const ids = new Map(asks.map((a) => [a.source, a.page]));
  const keys = new Map(view.map((x) => [x.index, recentKey(st, x)]));
  // a failed source asked again: the cards placed without it stay, its own join as a late source's
  const placed = mergedGrid(st).length > 0;
  useStore.setState({ loading: true, wsListNote: null, streams: st.streams.map((x) => (ids.has(x.src) ? { ...x, loading: true, slow: false, late: x.late || (placed && !!x.error), error: null, cooled: false } : x)) });
  const ctl = browseAbort ??= new AbortController();
  // the pages this request still owes: a source that answered it can already have its next page on its way in another request,
  // which this one's end says nothing about. Guard: probe-filters src:merge
  const owed = (x: Stream) => x.loading && !x.here && ids.get(x.src) === x.page + 1;
  const still = () => useStore.getState().streams.some(owed);
  const hold = setTimeout(() => {
    if (gen !== browseGen || !still()) return;
    useStore.setState({ streams: useStore.getState().streams.map((x) => (owed(x) ? { ...x, slow: true } : x)) });
    drainNow();
  }, HOLD_MS);
  const fail = (why: string) => {
    if (gen !== browseGen || ctl.signal.aborted || !still()) return;
    useStore.setState({ streams: useStore.getState().streams.map((x) => (owed(x) ? { ...x, loading: false, slow: false, error: why } : x)) });
    drainNow();
  };
  api.browseMany({ asks, query: list ? undefined : st.query || undefined, filter: ws, list, sort: sortOf(st.browseFilter) }, (l) => onLine(gen, l, keys.get(l.source) ?? null), ctl.signal)
    .then(() => fail("No answer"), (e) => fail(e instanceof Error ? e.message : String(e)))
    .finally(() => clearTimeout(hold));
}
// One source's page landed (or its error): into its stream, then the merge places what it can. `key`: what it answers, as it
// was asked (recentLists): the search or the filter may have changed since, its reload still in its pause. Guard: probe-steam
// browse:landWhileTyping
function onLine(gen: number, l: BrowseLine, key: string | null) {
  if (gen !== browseGen) return;
  const st = useStore.getState();
  const cur = st.streams.find((x) => x.src === l.source);
  const src = sourceAt(st, l.source);
  if (!cur || !src) return;
  const joins = !!l.items && (cur.slow || cur.late) && mergedGrid(st).length > 0;
  if (joins && painted !== undefined && painted !== st.wallpapers) {
    // come, so its request's end and the hold find nothing owed; still loading, so nobody asks for it again; late, slow or not,
    // so it joins as a late one and its row stops warning
    useStore.setState({ streams: st.streams.map((x) => (x === cur ? { ...x, here: true, late: true, slow: false } : x)) });
    afterPaint.push(() => onLine(gen, l, key));
    return;
  }
  let next: Stream;
  if (l.items) {
    const items = l.items.map((w) => ({ ...w, src: l.source }));
    const have = new Set(mergedGrid(st).map((w) => w.pageUrl));
    next = landed(cur, items, l.page, !!src.supportsPagination, mergeModeOf(st.browseFilter, st.streams.length === 1), have);
    const was = recentOf(key);
    if (l.page <= 1 || (was && was.page === l.page - 1)) keepRecent(key, { at: l.page <= 1 || !was ? Date.now() : was.at,
      items: l.page <= 1 || !was ? items : [...was.items, ...items], page: l.page, hasMore: next.hasMore });
  } else {
    // Steam's cooldown (SteamGate): its notice counts down (the Workshop's row; over the grid while it shows alone), and the
    // page is asked again at its end. Guard: probe-steam cool:browse, cool:end
    const cooled = l.status === 429 && st.noteSteamRefusal(new ApiError(l.error ?? "", 429, false, l.cooldownMs ?? null));
    next = { ...cur, loading: false, slow: false, error: l.error ?? "No answer", cooled };
    if (cooled) useStore.setState({ browseCooled: cur.page === 0 ? "reload" : "more" });
    // a list (a creator's, a scene's presets) says why in the grid, in its own words
    else if (src.supportsTagFilter && wireList(st) && cur.page === 0) useStore.setState({ wsListNote: { text: l.error ?? "" } });
  }
  const streams = useStore.getState().streams.map((x) => (x.src === l.source ? next : x));
  if (joins) { joinLate(streams, l.source); return; }
  useStore.setState({ streams });
  drainNow();
}
// a local set's list: nothing from /browse, and one key for every set (Browse keys its kept scroll on the set's own view)
const NO_ITEMS: Wallpaper[] = [];
// NONE_FOR: no source to show (every one switched off in Settings, or none ticked: Browse says so)
const LOCAL_FOR = "local", HIDDEN_FOR = "hidden", NONE_FOR = "none";
// grows with every change of the store's hidden cards: a resync's /hidden read that started before one is dropped (it may predate
// a Hide that landed meanwhile)
let hiddenGen = 0;
// GET /hidden is read by every pass and by Retry, and either may answer first: only a read asked after the one that shows is
// applied, and none once the page or an event has changed the list since. Guard: probe-intro intro:hiddenRetryLate
let hiddenAsks = 0, hiddenShown = 0;
const askHidden = () => {
  const ask = ++hiddenAsks, gen = hiddenGen;
  return (h: HiddenState) => {
    if (gen !== hiddenGen || ask < hiddenShown) return;
    hiddenShown = ask;
    useStore.setState({ hidden: { library: h.library ?? {}, browse: h.browse ?? {} }, hiddenGate: "open" });
  };
};
type FavSync = "none" | "open" | "check";
// the favourites' read on its way (loadFavorites): its promise, the sync it sent and the account epoch it started in, and the
// read wanted after it. favEpoch grows with every change of the usable sign-in (the subscription at the end of this file): a
// read that started for another account is dropped.
let favReading: Promise<void> | null = null, favAgain: FavSync | null = null, favFlight: { sync: FavSync; epoch: number } | null = null, favEpoch = 0;
const FAV_RANK = { none: 0, check: 1, open: 2 } as const;
let libDetailsReading: Promise<void> | null = null;
const libDetailsAsked = new Set<string>();
// an item's sidebar opening on `page` closes that page's filter panel, if it shows (docked: remembered closed; a drawer: shut)
function closeFiltersFor(page: FilterPage) {
  const s = useStore.getState();
  if (s.filterDrawer === page) useStore.setState({ filterDrawer: null });
  if ((page === "library" ? s.libFilterColHidden : s.filterColHidden) || !matchMedia(WF_DOCK_QUERY).matches) return;
  s.setFiltersOpen(page, false);
}
// The Workshop list fields' lookups (components/WorkshopListFields.tsx): each field's commit, a source switch, a sidebar
// row's fill and Clear all start a new generation, and a lookup answering for an older one is dropped, so the newest input
// wins across both fields. Guard: probe-steam list:race
let listGen = 0;
export const nextListGen = () => ++listGen;
export const listGenNow = () => listGen;
export const useStore = create<State>((set, get) => ({
  sources: [], browseOn: LS.get<string[] | null>("browseOn", null) ?? [], browseOnly: LS.get<string[] | null>("browseOnly", null), streams: [],
  wallpapers: [], loading: false, query: "", hasMore: true, downloads: {}, downloadStatus: {},
  browseFor: "", browseFilter: loadBrowseFilter(), browseSort: LS.get("browseSort", 0),
  wsList: null, wsListSort: LS.get<WsListSort>("wsListSort", "lastupdated") === "toprated" ? "toprated" : "lastupdated", wsListNote: null, browseExtra: null,
  wsFavs: null, wsLibDetails: {}, localSort: (() => { const v = LS.get<unknown>("wsLocalSort", DEFAULT_LOCAL_SORT); return isLocalSort(v) ? v : DEFAULT_LOCAL_SORT; })(),
  weFilter: loadBrowseFilter(FILTER_KEY.weLocal), libFilter: loadBrowseFilter(FILTER_KEY.library), webFilter: loadBrowseFilter(FILTER_KEY.web),
  hidden: NO_HIDDEN, hiddenGate: "wait", hiddenRetry: null, hiddenDamaged: null,
  filterCollapsed: LS.get<string[]>("browseFilterCollapsed", ["features"]),
  scenePropsFolded: LS.get<boolean>("scenePropsFolded", false) === true,
  // the docked filter panel closed; remembered
  filterColHidden: LS.get<boolean>("browseFilterHidden", false), libFilterColHidden: LS.get<boolean>("libFilterHidden", false), filterDrawer: null,
  libraryItems: [], libraryRead: false, libraryError: null, libQuery: "", libSort: LS.get("libSort", 5), undoDepth: 0,
  playlist: [], playlistSettings: DEFAULT_PS, playlistName: null, playlistNames: [], playlistRows: {}, barOf: "all",
  steam: null, qrOpen: false, qrPng: null, pwLogin: null, steamTodo: null, libraryOps: [],
  steamCoolUntil: 0, steamCoolEnds: 0, steamCoolLeft: "", browseCooled: null,
  noteSteamRefusal(e) {
    if (!(e instanceof ApiError) || e.status !== 429) return false;
    if (e.cooldownMs != null) applyCooldown(e.cooldownMs, "refusal");
    return get().steamCoolUntil > 0;
  },
  subProgress: {}, wsStateTick: 0,
  themes: [], theme: null, settings: null, playingPath: null, playStarting: false, playStartingOn: "all", scenesBlocked: null, vramHold: null, wallpaperPaused: false, status: "", statusPlaying: true, notices: {}, downloadFailed: {}, failNoted: {}, screens: null, selected: "all", picked: "all", playingBy: {}, error: null, importAt: null,
  libFocus: null, libPick: 0, welcomeOpen: false, nav: null, browseFocus: null, previewPref: { library: null, browse: null }, appActive: true,

  // The backend may be unreachable right now: restarting (`dotnet watch` on a source change — whose HMR update re-runs
  // this init into that very gap — or a relaunch). Retry until it answers; a read that failed never becomes what the
  // page shows (a failed /library taken as [] would say "Library is empty" for good while a wallpaper plays).
  async init() {
    browseLoaded = false;
    eventsOpened.then(() => rereadPlaying(set, get));
    // a library read unanswered by now: the backend is down, not slow, and the Library says so with Retry while this keeps
    // trying. One that answered while a read its cards wait for (the settings) is still out shows now; while /hidden is, the
    // Library says that instead of showing the cards (hiddenGate; readBackend's own bound).
    // Guard: probe-intro intro:dead, intro:hiddenHang
    setTimeout(() => {
      if (get().libraryRead || get().libraryError) return;
      if (libraryAnswer) set({ libraryItems: keepSame(get().libraryItems, libraryAnswer), libraryRead: true });
      else set({ libraryError: BACKEND_DOWN_WORDS });
    }, BACKEND_DOWN_MS);
    for (let i = 0; !(await get().resync()); i++) {
      // the backend went away in that pass: a first load that left Browse empty went with it, and is due again.
      // Guard: probe-intro browse:gone
      if (!get().wallpapers.length) browseLoaded = false;
      await new Promise((r) => setTimeout(r, Math.min(250 * 2 ** i, 2000)));
    }
    if (!browseLoaded) await loadBrowse(get); // the settings or the sources couldn't be read
  },
  // API: everything the page mirrors from the backend, read as one — at start (init) and after every WS reconnect
  // (App.tsx: a backend restart or any gap in the push events — what changed meanwhile was never pushed). Each piece
  // is applied only when ITS read succeeded; a failed one keeps what's shown. true = no read failed for want of a
  // backend (an HTTP error from a live one isn't retried). Overlapping calls coalesce into one more pass.
  // `fresh` starts a pass of its own that later calls join; the pass it replaced applies nothing if it ever answers
  // (readBackend's passGen). Guard: probe-intro intro:hung
  async resync(fresh = false) {
    if (resyncing && !fresh) { resyncAgain = true; return resyncing; }
    const run = async () => {
      let ok: boolean, gen: number;
      do { resyncAgain = false; gen = playGen; ok = await readBackend(set, get); } while (resyncAgain && resyncing === mine);
      // the event that ends a Play's state may have come while the socket was down; a Play pressed after this pass's
      // reads began keeps its own (its request may still be out). A replaced pass read nothing it applies: it ends none.
      if (resyncing === mine && get().playStarting && gen === playGen) playStarting(set, false);
      return ok;
    };
    const mine: Promise<boolean> = run().finally(() => { if (resyncing === mine) resyncing = null; });
    resyncing = mine;
    return mine;
  },

  // ---- browse ----
  // A tick in the Sources section: the grid merges the new view from its top; what each source answered lately comes back
  // with no request (recentLists). Guard: probe-filters src:merge, src:empty
  tickSource(name, on) {
    const cur = get().browseOn;
    if (on !== cur.includes(name)) setTicks(on ? [...cur, name] : cur.filter((x) => x !== name));
  },
  // "Tick all" over an empty grid: every source the section shows, in one reload (one per tick would ask the first ones again
  // each time). One switched off in Settings stays unticked. Guard: probe-filters src:empty
  tickAll() {
    const cur = get().browseOn, add = shownSources(get()).map((x) => x.name).filter((n) => !cur.includes(n));
    if (add.length) setTicks([...cur, ...add]);
  },
  // A click on a source's name: only it shows (the other ticks kept aside); the same click again, while it shows alone, brings
  // them back. The Workshop's own name also leaves a list (a creator's, a scene's presets) for the whole Workshop.
  // `back` false (the welcome's "Browse the Workshop"): it shows that source however often it is pressed, the ticks kept
  // aside stay there. Guard: probe-filters src:only, probe-firstrun welcome:workshop
  onlySource(name, back = true) {
    const { browseOn: cur, browseOnly: prev } = get();
    const alone = cur.length === 1 && cur[0] === name;
    const leaveList = !!get().wsList && !!get().sources.find((x) => x.name === name)?.supportsTagFilter;
    if (alone && !(back && prev) && !leaveList) return;
    const next = alone && back && prev ? prev : [name];
    const kept = !alone ? cur : back ? null : prev;
    nextListGen();
    set({ browseOn: next, browseOnly: kept, browseFocus: null, ...(leaveList ? { wsList: null, wsListNote: null } : {}) });
    LS.set("browseOn", next); LS.set("browseOnly", kept);
    void get().reload({ recent: true });
  },
  // the failed ones among these asked again, in one stream
  retrySources(indexes) {
    const again = get().streams.filter((x) => x.error && indexes.includes(x.src));
    if (again.some((x) => x.cooled) && !get().streams.some((x) => x.cooled && !again.includes(x))) set({ browseCooled: null });
    askPages(browseGen, again.map((x) => ({ source: x.src, page: x.page + 1 })));
  },
  retryCooled() {
    const cooled = get().streams.filter((x) => x.cooled);
    set({ browseCooled: null });
    askPages(browseGen, cooled.map((x) => ({ source: x.src, page: x.page + 1 })));
  },
  tickedSources() { const s = get(); return shownSources(s).filter((x) => s.browseOn.includes(x.name)); },
  viewSources() {
    const t = get().tickedSources(), ws = t.find((x) => x.supportsTagFilter);
    return ws && get().workshopMode() ? [ws] : t;
  },
  // the Workshop's own views show it alone (docs/decisions.md § "Merge Browse's sources into one grid…"): the other rows dim
  // with this reason and keep their ticks. Guard: probe-filters src:wsMode
  workshopMode() {
    const s = get();
    if (!s.tickedSources().some((x) => x.supportsTagFilter)) return null;
    const l = s.wsList;
    if (l) return l.kind === "presets" ? "A scene's presets list shows only the Workshop" : "A creator's list shows only the Workshop";
    const m = s.setModes();
    if (!isLocalSet(m)) return null;
    return m.fav === "inc" ? "Favourites shows only the Workshop" : "In my library shows only the Workshop";
  },
  setWsList(l) {
    const ws = shownSources(get()).find((x) => x.supportsTagFilter);
    if (!ws) return;
    const cur = get().wsList;
    // the same list again (kind + id: the field's words and the scene aren't the list) only takes the newer words
    const same = get().browseOn.includes(ws.name) && (cur?.kind ?? null) === (l?.kind ?? null) && cur?.id === l?.id;
    if (same) { if (l) set({ wsList: l }); return; }
    // this reload reads the filter as it is now: a filter change's pending (debounced) reload would ask again (Clear all
    // clears the tags, then the list)
    clearTimeout(filterTimer);
    // a list shows the Workshop (alone: workshopMode), ticked for it if it wasn't
    const on = l && !get().browseOn.includes(ws.name) ? [...get().browseOn, ws.name] : get().browseOn;
    if (on !== get().browseOn) LS.set("browseOn", on);
    set({ browseOn: on, wsList: l, wsListNote: null, browseFocus: null });
    void get().reload({ fresh: ownsWorkshop });
  },
  setWsListSort(v) { set({ wsListSort: v }); LS.set("wsListSort", v); if (get().wsList) get().reload({ fresh: ownsWorkshop }); },
  // a search kept from lately shows at once (no typing pause to wait for: nothing is asked); any other waits for the pause
  setQuery(q) {
    set({ query: q }); clearTimeout(searchTimer);
    // every source of the view kept: the list shows with nothing asked
    const view = get().viewSources();
    if (view.length && view.every((x) => recentOf(recentKey(get(), x)))) { void get().reload({ recent: true }); return; }
    searchTimer = setTimeout(() => get().reload({ recent: true }), 200);
  },
  // the Workshop is ticked (its filter, list and Yours rows apply)
  isWorkshop() { return get().tickedSources().some((x) => x.supportsTagFilter); },
  // Browse's column shows while a source is shown: its Sources section heads it; its own rows (Hidden, for every source) are
  // the "web" scope's, each source's own filters their source's scope. Guard: probe-filters src:rows, wf:workshopOnly
  browseScope() { return shownSources(get()).length ? "web" : null; },
  hiddenViewOn() { return !!get().browseScope() && get().webFilter.include.includes(HIDDEN_TAG); },
  setHidden(h) { hiddenGen++; set({ hidden: { library: h.library ?? {}, browse: h.browse ?? {} }, hiddenGate: "open" }); },
  showAllCards() { set({ hiddenGate: "open" }); }, // the hidden ones leave should /hidden answer after all
  async retryHidden() {
    if (retryingHidden) return;
    retryingHidden = true;
    const apply = askHidden(), slow = setTimeout(() => set({ hiddenRetry: "Trying again…" }), HIDDEN_RETRY_SAY_MS);
    try {
      apply(await api.hidden(AbortSignal.timeout(BACKEND_DOWN_MS)));
    } catch (e) {
      // the count makes the same reason read as a new try. Guard: probe-intro intro:hiddenFail, browse:hiddenFail
      hiddenRetries++;
      set({ hiddenRetry: `Tried again${hiddenRetries > 1 ? ` ${hiddenRetries} times` : ""}: ${whyFailed(e)}.`, hiddenDamaged: damagedOf(e) });
    } finally { clearTimeout(slow); retryingHidden = false; }
  },
  async startHiddenOver() {
    if (startingHiddenOver) return;
    startingHiddenOver = true;
    const gen = hiddenGen, slow = setTimeout(() => set({ hiddenRetry: "Starting over…" }), HIDDEN_RETRY_SAY_MS);
    try {
      const h = await api.startHiddenOver(AbortSignal.timeout(BACKEND_DOWN_MS));
      if (gen === hiddenGen) get().setHidden(h); // else its own broadcast, or a later change's, came first
      set(undoOf(h.undo));
      get().setStatus(h.keptAs ? `Started over: nothing is hidden. The old list is kept as ${h.keptAs}.` : "The list of hidden wallpapers can be read again.");
    } catch (e) {
      set({ hiddenRetry: `Couldn't start over: ${whyFailed(e)}.`, hiddenDamaged: damagedOf(e) });
    } finally { clearTimeout(slow); startingHiddenOver = false; }
  },
  // Hide: the cards leave their grid at once (the store's copy first), then the backend keeps it and puts it on the Undo stack
  // (the top bar's Undo, as for a removal); a refusal puts back only the cards this Hide took (another Hide or Unhide that
  // landed meanwhile stays). Guard: probe-hidden hide:lib, hide:browse
  async hideCards(scope, entries) {
    if (!entries.length) return;
    if (scope === "browse") for (const x of entries) get().dismissFailed(failKeyOf(x.card ?? { pageUrl: x.key }));
    const before = get().hidden;
    const map = { ...before[scope] };
    // a Browse card is hidden on the source it came from (its card says which)
    const sourceOf = (e: HideEntry) => e.source ?? (scope === "browse" && e.card?.src != null ? get().sources.find((x) => x.index === e.card!.src)?.name : undefined);
    const took = entries.filter((e) => !map[e.key]).map((e) => e.key);
    for (const e of entries) map[e.key] ??= { title: e.title, source: sourceOf(e), card: e.card ?? null };
    hiddenGen++; set({ hidden: { ...before, [scope]: map } });
    const undoMine = () => { const cur = get().hidden, m = { ...cur[scope] }; for (const k of took) delete m[k]; hiddenGen++; set({ hidden: { ...cur, [scope]: m } }); };
    try {
      const h = await api.hide(scope, entries.map((e) => ({ ...e, source: sourceOf(e) })));
      get().setHidden(h); set(undoOf(h.undo)); // Guard: probe-hidden hide:undoHeld
      get().setStatus(entries.length === 1 ? `Hidden: ${entries[0].title}. Undo brings it back.` : `Hidden: ${wallpapers(entries.length)}. Undo brings them back.`);
    } catch (e) {
      undoMine();
      get().tell(`Couldn't hide ${entries.length === 1 ? entries[0].title : wallpapers(entries.length)}: ${(e as Error).message}`, { not: scope === "browse" ? "browse" : undefined });
      if (scope === "browse") for (const x of entries) get().failItem(failKeyOf(x.card ?? { pageUrl: x.key }), `Couldn't hide it: ${(e as Error).message}`, () => { void get().hideCards(scope, [x]); });
    }
  },
  async unhideCards(scope, keys, titles) {
    if (!keys.length) return;
    const before = get().hidden;
    const map0 = before[scope], map = { ...map0 };
    if (scope === "browse") for (const k of keys) get().dismissFailed(failKeyOf(map0[k]?.card ?? { pageUrl: k }));
    const gave = keys.flatMap((k) => (map[k] ? [[k, map[k]] as const] : []));
    for (const k of keys) delete map[k];
    hiddenGen++; set({ hidden: { ...before, [scope]: map } });
    try {
      get().setHidden(await api.unhide(scope, keys));
      get().setStatus(keys.length === 1 ? `Unhidden: ${titles[0] ?? ""}` : `Unhidden: ${wallpapers(keys.length)}`);
    } catch (e) {
      // only the cards this Unhide showed go back (the same as Hide's refusal)
      const cur = get().hidden, m = { ...cur[scope] };
      for (const [k, v] of gave) m[k] ??= v;
      hiddenGen++; set({ hidden: { ...cur, [scope]: m } });
      get().tell(`Couldn't unhide: ${(e as Error).message}`, { not: scope === "browse" ? "browse" : undefined });
      if (scope === "browse") keys.forEach((k, i) => get().failItem(failKeyOf(map0[k]?.card ?? { pageUrl: k }), `Couldn't unhide it: ${(e as Error).message}`, () => { void get().unhideCards(scope, [k], [titles[i] ?? ""]); }));
    }
  },
  setModes() { return setModesOf(get().browseFilter, favoritesUsable(get().steam)); },
  localSetOn() { return get().isWorkshop() && isLocalSet(get().setModes()); },
  // API: GET /workshop/my-favorites. One read at a time. A call while one runs for the same account and reaches as far (an
  // open covers a check; the start's and a reconnect's reloads, Browse's open beside a row's) is that read: the backend's open
  // isn't throttled, so each one asked would start Steam's diff again. A "none" (a newer version was announced, and the read
  // on its way may predate it), a farther reach or another account's reads once more right after it. A read is dropped when
  // the store already holds a newer version (a later read landed first) or the account changed meanwhile.
  // Guard: probe-steam yours:oneOpen, yours:signOut
  async loadFavorites(sync) {
    if (favReading) {
      const f = favFlight;
      if (sync !== "none" && f && f.epoch === favEpoch && FAV_RANK[sync] <= FAV_RANK[f.sync]) return favReading;
      if (!favAgain || FAV_RANK[sync] > FAV_RANK[favAgain]) favAgain = sync;
      return favReading;
    }
    favReading = (async () => {
      let s: FavSync | null = sync;
      while (s) {
        favAgain = null;
        const epoch = favEpoch;
        favFlight = { sync: s, epoch };
        try {
          const r = await api.workshopMyFavorites(s);
          const cur = get().wsFavs;
          if (epoch === favEpoch && (!r.signedIn || !cur || r.version >= cur.version))
            set({ wsFavs: { ...r, ids: new Set(r.items.map((w) => w.workshopId).filter((x): x is string => !!x)) } });
        } catch { /* the backend is away: what shows stays */ }
        s = favAgain;
      }
    })().finally(() => { favReading = null; favFlight = null; });
    return favReading;
  },
  // API: WS workshop-favorites (no ids): read the list again while a Favourites row uses it and the copy held is older — a
  // first load's pages fill the grid as they come, a star (here, on Steam) joins or leaves it with no reload.
  // Guard: probe-steam yours:loadLine, yours:starLive
  favoritesChanged(version) {
    const f = get().wsFavs;
    if (favoritesWanted(get()) && (!f || version > f.version)) get().loadFavorites("none");
  },
  // API: POST /workshop/details, at most 2000 ids an ask
  async loadLibDetails() {
    if (libDetailsReading) return libDetailsReading;
    libDetailsReading = (async () => {
      const held = get().wsLibDetails;
      const ids = [...new Set(get().libraryItems.map((i) => i.workshopId).filter((id): id is string => !!id && /^\d+$/.test(id)))]
        .filter((id) => !(id in held) && !libDetailsAsked.has(id));
      for (let i = 0; i < ids.length; i += 2000) {
        const batch = ids.slice(i, i + 2000);
        try {
          const r = await api.workshopDetails(batch);
          for (const id of batch) libDetailsAsked.add(id); // Steam has nothing on the rest: their cards come from the library
          if (r.items.length) set({ wsLibDetails: { ...get().wsLibDetails, ...Object.fromEntries(r.items.map((w) => [w.workshopId!, w])) } });
        } catch { /* asked again the next time the set shows */ }
      }
    })().finally(() => { libDetailsReading = null; });
    return libDetailsReading;
  },
  setLocalSort(v) { if (!isLocalSort(v)) return; set({ localSort: v }); LS.set("wsLocalSort", v); },
  // update the filter instantly (UI is snappy) but DEBOUNCE the network reload — rapid chip toggles
  // would otherwise fire a full refetch + grid re-render each → laggy.
  setBrowseFilter(p) { const bf = { ...get().browseFilter, ...p }; set({ browseFilter: bf }); LS.set("browseFilter", bf); clearTimeout(filterTimer); filterTimer = setTimeout(() => get().reload({ fresh: ownsWorkshop }), 280); },
  setBrowseSort(i) { set({ browseSort: i }); LS.set("browseSort", i); }, // client-side (WE-local; single page)
  // a tag is in include XOR exclude; the same debounced reload as every filter change, but for the Yours rows ("In my
  // library", "Favourites": below)
  setTagState(tag, st, scope = "workshop") {
    // the Favourites row can only be cleared while the favourites can't be read. Guard: probe-filters wf:yours:*
    if (tag === FAVORITES_TAG && st !== null) {
      if (favoritesSignedOut(get().steam)) return;
      // The page shows before Steam's status has answered: the click is kept and means nothing until it does, as a saved ✓ at
      // start; Browse and the Library then read the favourites themselves. Asked again here, for the page's own read may have
      // failed; when this one does too, the click goes back and the reason is said. Guard: probe-steam yours:steamLate,
      // yours:steamUnknown
      if (!get().steam) get().loadSteam().catch((e) => {
        if (get().steam) return;
        const f = filterOf(get(), scope), was = f.include.includes(tag) ? "inc" : f.exclude.includes(tag) ? "exc" : null;
        if (was !== st) return;
        get().setTagState(tag, null, scope);
        get().tell(`Couldn't use Favourites: ${whyFailed(e)}`);
      });
    }
    const { include, exclude } = filterOf(get(), scope);
    const inc = include.filter((t) => t !== tag), exc = exclude.filter((t) => t !== tag);
    if (st === "inc") inc.push(tag); else if (st === "exc") exc.push(tag);
    // a Yours row filters what the page holds (Browse's render; views/localSet.ts): no request of its own; one that starts or
    // ends a local set reloads through the localSetOn subscription below. Guard: probe-steam yours:combos, yours:noScan
    if (scope === "workshop" && tag.startsWith("@")) {
      const bf = { ...get().browseFilter, include: inc, exclude: exc }; set({ browseFilter: bf }); LS.set("browseFilter", bf);
      if (tag === FAVORITES_TAG && st !== null && get().steam) get().loadFavorites("open");
      if (tag === LIBRARY_TAG && st === "inc") get().loadLibDetails();
      return;
    }
    get().setFilterIn(scope, { include: inc, exclude: exc });
  },
  // the Workshop's filter reloads (debounced); a local one is the list's own render — no request, nothing to wait for
  setFilterIn(scope, p) {
    if (scope === "workshop") { get().setBrowseFilter(p); return; }
    const f = { ...filterOf(get(), scope), ...p };
    set(scope === "library" ? { libFilter: f } : scope === "web" ? { webFilter: f } : { weFilter: f }); LS.set(FILTER_KEY[scope], f);
  },
  clearTags(scope = "workshop") { const f = filterOf(get(), scope); if (f.include.length || f.exclude.length) get().setFilterIn(scope, { include: [], exclude: [] }); },
  // Guard: probe-filters swap:browse, swap:library, panel:persist
  setFiltersOpen(page, open) {
    if (!matchMedia(WF_DOCK_QUERY).matches) {
      const d = get().filterDrawer;
      if (open || d === page) set({ filterDrawer: open ? page : null });
    } else if (page === "library") { set({ libFilterColHidden: !open }); LS.set("libFilterHidden", !open); }
    else { set({ filterColHidden: !open }); LS.set("browseFilterHidden", !open); }
    if (open) { if (page === "library") get().focusLib(null); else get().focusBrowse(null); }
  },
  toggleFilterGroup(id) {
    const c = get().filterCollapsed, n = c.includes(id) ? c.filter((x) => x !== id) : [...c, id];
    set({ filterCollapsed: n }); LS.set("browseFilterCollapsed", n);
  },
  setScenePropsFolded(v) { if (v === get().scenePropsFolded) return; set({ scenePropsFolded: v }); LS.set("scenePropsFolded", v); },
  // API: every Browse list read carries the generation it started in (`browseGen`): a tick, search, filter, sort or refresh
  // starts a new one, and a page from an older one is dropped (its stream aborted) — else a slow source's page would land in
  // the list asked after it
  async reload(o) {
    // every reload reads the search as it is now: a typing pause still running has nothing left to ask, and at its end it would
    // show a list kept from before over the one a tick or Refresh asked. Guard: probe-steam browse:pillWhileTyping
    clearTimeout(searchTimer);
    get().notify("browse:grid", ""); // a failed read's reason belongs to that read
    browseAbort?.abort(); browseAbort = null;
    const settle = (browseFor: string) => {
      ++browseGen;
      set({ loading: false, hasMore: false, streams: [], wallpapers: NO_ITEMS, wsListNote: null, browseCooled: null, browseFor });
    };
    // no source left to show (every one switched off in Settings, or none ticked): Browse's empty state says so, nothing is asked
    if (get().sources.length && !get().viewSources().length) { settle(NONE_FOR); return; }
    // the Hidden row's ✓: Browse shows the view's hidden cards from the store (Browse.tsx). Guard: probe-hidden hide:filter
    // (a view of the page's own: a refused list's cooldown notice and its read at the end go. Guard: probe-steam cool:local)
    if (get().hiddenViewOn()) { settle(HIDDEN_FOR); return; }
    // a local set is the page's own: no /browse and no placeholders (hasMore false); the shown set follows the store's
    // favourites and library. Guard: probe-steam yours:noScan, yours:big
    if (get().localSetOn()) {
      settle(LOCAL_FOR);
      const m = get().setModes();
      if (m.fav && !get().wsFavs) get().loadFavorites("open");
      if (m.lib === "inc") get().loadLibDetails();
      return;
    }
    const st = get(), view = st.viewSources();
    const asked = browseRequestKey(st);
    const gen = ++browseGen;
    const mode = mergeModeOf(st.browseFilter, view.length === 1);
    // each source starts from what it answered lately (a search's way back, a tick; `fresh`: only the sources a change is
    // theirs, as the Workshop's filter or list, ask again, so the others are asked no more often than alone), else asks its
    // first page
    const streams = view.map((x) => {
      const s = newStream(x.index, x.pageSizeHint);
      const kept = o?.recent || (o?.fresh && !o.fresh(x)) ? recentOf(recentKey(st, x)) : null;
      // the rest are on their way from the start: one that wasn't yet read as answered with nothing, and emptied the grid
      return kept ? landed(s, kept.items, kept.page, kept.hasMore, mode, NO_KEYS) : { ...s, loading: true };
    });
    // PERF: a view that shares no source with the one shown drops the old list at once (its placeholders show meanwhile): its
    // cards unmount and abort their thumbnails' loads (components/Card.tsx), which held the media origin's connections ahead of
    // the new view's. One that shares a source keeps it until the new merge places its first cards. Guard: matrix browse:switchSource
    const shares = st.wallpapers.some((w) => view.some((x) => x.index === w.src));
    replaceGen = gen; forGen = { gen, asked };
    set({ streams, loading: false, wsListNote: null, browseCooled: null, ...(shares ? {} : { wallpapers: NO_ITEMS, hasMore: true, browseFor: "" }) });
    drainNow();
    askPages(gen, streams.filter((x) => x.page === 0).map((x) => ({ source: x.src, page: 1 })));
  },
  // The grid's placeholders came near the view: the next page of every source whose buffer runs low, in one stream; a source
  // is asked only as fast as its share of the grid is shown, one page on its way at a time. Guard: scripts/test-browse-stream.sh,
  // probe-filters src:merge
  async loadMore() {
    const st = get();
    // no card may show yet: the placeholders stay in view whatever lands, and would ask page after page
    if (st.localSetOn() || st.hiddenViewOn() || st.hiddenGate !== "open") return;
    // only the shown list's next page: in a search's typing pause or a filter's (its reload still to come) the page asked
    // would be the new search's, appended to the old list, one more read of Steam for nothing. Guard: probe-steam
    // browse:moreWhileTyping
    if (browseRequestKey(st) !== st.browseFor) return;
    askPages(browseGen, st.streams.filter(wantsPage).map((x) => ({ source: x.src, page: x.page + 1 })));
  },
  retryBrowse() {
    // the placeholders while it is asked: where the cards would be, or after them when it is a next page
    if (!get().wallpapers.length || replaceGen !== browseGen) set({ hasMore: true });
    get().retrySources(get().streams.filter((x) => !x.cooled).map((x) => x.src));
  },
  async download(source, w, apply, oneOff = false) {
    // under way already (in a selection, a second double-click or Enter, its pasted link): never a second request, which its
    // Cancel wouldn't stop with the first. An apply asked for meanwhile plays on the screen shown now, once the download is in.
    // Guard: probe-libops browse:dlTwice, browse:dlThenApply, browse:dlThenLink
    if (w.pageUrl in get().downloads) {
      const run = dlRuns[w.pageUrl];
      if (apply && run) applyAfter(get, run, get().selected, w.title);
      return;
    }
    // the one rule (components/subscribeMode.ts actionBlocked): every way in (a button, Enter, a double-click, a selection)
    // stops here with the reason, nothing sent. Guard: probe-steam side:blocked:download
    const off = isWorkshopItem(w) ? actionBlocked(get().settings, get().steam, oneOff ? "oneOff" : "download") : null;
    const run = newRun(), ctrl = run.ctrl;
    const key = failKeyOf(w), fail = (text: string) => get().failItem(key, text, () => { void get().download(source, w, apply || run.applyTo.length > 0, oneOff); });
    if (off) { fail(off); return; }
    // the user may be on another tab by now: said there too
    const failed = (why: string) => { fail(`Download failed: ${why}`); get().tell(`Couldn't download ${w.title}: ${why}`, { not: onBrowse(get(), key) }); };
    // an apply is for the screen shown when it was asked for, however long the download takes; a Retry is a new click, for the
    // screen shown then. Guard: probe-screens screens:apply:download
    const target = get().selected;
    get().dismissFailed(key);
    if (apply) run.on = target;
    dlRuns[w.pageUrl] = run;
    let end: DlEnd = null;
    set({ downloads: { ...get().downloads, [w.pageUrl]: 0 } });
    try {
      const item = await api.download(source, w, apply, target, ctrl.signal, oneOff);
      if (item.skipped) return; // the Steam to-do's Skip / Stop
      await get().loadLibrary();
      end = { path: item.videoPath, title: item.title };
      // downloaded but not played: a preset still without its base, or a screen that refuses it (no scenes there, unplugged
      // since the click): with why. Guard: probe-screens screens:apply:refused
      if (item.notApplied) {
        const why = cantPlay("it", item.notApplied, get().screens?.screens.map((x) => x.name));
        get().tell(`Downloaded: ${w.title}. ${why}`, { not: onBrowse(get(), key) });
        get().failItem(key, `Downloaded. ${why}`, () => { void get().applyItem(item.videoPath, true); }, true);
        return;
      }
      // nothing more to say: the card and the sidebar show the download's end, the Library's line what an apply plays
    } catch (e) {
      // on its card and in its sidebar, with a Retry. Guard: probe-libops notice:browseFail
      if (!ctrl.signal.aborted) { failed((e as Error).message); end = { why: (e as Error).message }; }
    } finally { await endRun(get, set, w.pageUrl, run, end); }
  },
  // the sidebar's Redownload of a Workshop item Steam left empty (POST /library/redownload: the download mode's order). Its
  // progress rides the item's page URL as a Browse download's does (WS download-progress), so the button shows it; the
  // backend's library-item-changed {downloadIncomplete: false} heals the card. Guard: probe-sidebar lib:incomplete
  async redownload(item) {
    if (!item.workshopId) return;
    const off = actionBlocked(get().settings, get().steam, redownloadAction(item));
    // why not: the Library's line, and the sidebar's own notice of the empty download (ItemSide.tsx IncompleteNotice)
    const refused = (why: string) => { get().tell(why, { not: "browse" }); get().failItem(failKeyOf(item), why, () => { void get().redownload(item); }, true); };
    if (off) { refused(off); return; }
    const page = steamPageUrl(item.workshopId);
    if (page in get().downloads) return;
    get().dismissFailed(failKeyOf(item));
    const run = dlRuns[page] = newRun(); // its Browse card's Cancel stops it. Guard: probe-libops browse:redownload
    let end: DlEnd = null;
    set({ downloads: { ...get().downloads, [page]: 0 } });
    try {
      const r = await api.libraryRedownload(item.videoPath, run.ctrl.signal);
      if (r.done) { end = { path: item.videoPath, title: item.title }; get().itemChangedByBackend(item.videoPath, { downloadIncomplete: false }); get().setStatus(`Downloaded again: ${item.title}`); }
      else refused(r.message);
    } catch (e) {
      if (!run.ctrl.signal.aborted) { end = { why: (e as Error).message }; get().setError(`Redownload failed: ${(e as Error).message}`); }
    } finally { await endRun(get, set, page, run, end); }
  },
  // cancel an in-flight download, and the applies waiting for it (it may have landed already, its library read still out)
  cancelDownload(id) { const run = dlRuns[id]; if (run) { run.applyTo = []; unsayApply(get, run); run.ctrl.abort(); } },
  setDownload(id, v, status, cooldownMs) {
    if (!(id in get().downloads)) return; // a late event for a download that already ended (finished / cancelled)
    // held for Steam's cooldown: the event says how long is left, the one end every notice counts down to (applyCooldown)
    if (typeof cooldownMs === "number" && cooldownMs > 0) applyCooldown(cooldownMs, "refusal");
    if (status === undefined) { set({ downloads: { ...get().downloads, [id]: v } }); return; }
    // the step shows on its card and in the sidebar (components/DownloadStep.tsx): Browse has no status line. A link import
    // whose dialog was closed has neither: the Library's line says its step
    const said = get().downloadStatus[id] !== status && linkImports.has(id) && get().importAt !== linkImports.get(id);
    set({ downloads: { ...get().downloads, [id]: v }, downloadStatus: { ...get().downloadStatus, [id]: status } });
    if (said) {
      const words = status === DOWNLOAD_HELD ? "Download held until Steam's limit ends" : status;
      get().setStatus(words, false); get().notify("screens", words, 6000);
    }
  },
  async stop() {
    askedFor("all");
    try { await api.stop(); } catch (e) { get().tell(`Couldn't stop: ${whyFailed(e)}`); return; } // Guard: probe-screens screens:status:stopFails
    set({ playingBy: {}, playingPath: null }); get().setStatus("Stopped");
  },
  resetAllSettings() {
    // spread defaults over current → preserves daemon-owned fields (lastSession, steam tokens) the
    // backend also guards; re-applies the default theme's CSS vars (settings.theme alone won't).
    const s = { ...(get().settings ?? {}), ...SETTINGS_DEFAULTS };
    set({ settings: s }); api.saveSettings(s).catch(() => {});
    get().applyTheme(SETTINGS_DEFAULTS.theme as string);
    get().notify("settings:reset", "Settings are back to their defaults");
  },
  addManyToPlaylist(paths) {
    const set0 = new Set(get().playlist);
    set({ playlist: [...get().playlist, ...paths.filter((p) => !set0.has(p))] }); bars.edited();
  },
  removeManyFromPlaylist(paths) {
    const rm = new Set(paths);
    set({ playlist: get().playlist.filter((p) => !rm.has(p)) }); bars.edited();
  },
  failItem(key, error, retry, noted = false) {
    failRetry[key] = retry;
    set({ downloadFailed: { ...get().downloadFailed, [key]: error }, failNoted: { ...get().failNoted, [key]: noted } });
  },
  dismissFailed(key) {
    delete failRetry[key];
    if (!(key in get().downloadFailed)) return;
    const f = { ...get().downloadFailed }, n = { ...get().failNoted }; delete f[key]; delete n[key];
    set({ downloadFailed: f, failNoted: n });
  },
  retryFailed(key) { const again = failRetry[key]; get().dismissFailed(key); again?.(); },
  unsubEnded(why) {
    const ended: string[] = [];
    for (const [id, u] of unsubAsked) {
      if (Date.now() < u.due) continue; // still in its Undo window: this end was an earlier one's
      unsubAsked.delete(id); ended.push(id);
      if (why) get().failItem(steamPageUrl(id), why, u.retry);
    }
    if (why) get().notify("screens", why, 8000, true, ended.length && ended.every((id) => onBrowse(get(), steamPageUrl(id))) ? "browse" : undefined);
  },
  // one that comes while another is on screen joins it, so neither is lost unread; an empty one clears it, as dismissing
  // does, and after that a new one stands alone. Guard: probe-hidden undo:readFails, undo:fails
  setError(e) { const up = get().error; set({ error: !up || !e ? e || null : up.split("\n\n").includes(e) ? up : `${up}\n\n${e}` }); },
  dismissError() { set({ error: null }); },

  // ---- library ----
  // Retry on the Library's error: everything read again, as at start (a refused read may have been the backend restarting),
  // in a pass of its own: no request has a time limit, so a read of the pass before may never answer. Guard: probe-intro intro:hung
  async retryLibrary() {
    // Browse's first load, still due, is the pass's own (readBackend); a later Retry reads its list again
    const again = browseLoaded;
    if (await get().resync(true) && (again || !browseLoaded)) await loadBrowse(get);
  },
  // The Undo count is read beside the library, never after it: a slow library read would hold the Undo of another page's
  // delete back. Guard: probe-hidden undo:heldReads
  async loadLibrary() {
    const gen = ++libraryGen;
    api.undoDepth().then((d) => set(undoOf(d)), () => {});
    const items = await api.library();
    if (!libraryNewest(gen)) return;
    set({ libraryItems: keepSame(get().libraryItems, itemsEdited.over(items, gen)), libraryRead: true });
  },
  // optimistic per-item patch (volume/speed override etc.) so consumers — incl. the live WallpaperBg —
  // reflect a change instantly without waiting for a full library reload.
  // Kept over a library read that doesn't know it yet (store/itemEdits.ts). Guard: lint/item-edits.mjs
  patchLibraryItem(path, partial, unsaved = false) { itemsEdited.note(path, partial, libraryGen, unsaved); set((s) => ({ libraryItems: s.libraryItems.map((i) => i.videoPath === path ? { ...i, ...partial } : i) })); },
  async saveItem(path, save) {
    const answered = itemsEdited.saving(path);
    try { const r = await save; answered(libraryGen); return r; }
    catch (e) {
      answered(null);
      clearTimeout(refusedTimer); refusedTimer = setTimeout(() => { get().loadLibrary().catch(() => {}); }, 50); // once for a selection's
      throw e;
    }
  },
  // API: `library-item-changed` — the backend changed an item itself (a volume keybind on a wallpaper with its
  // own volume, `VolumeKeyTarget`): the grid's copy — the sidebar reads it from there (else it would show — and its next
  // slider save restore — the old value)
  async setPerScreen(path, on) {
    const { volumeOverride, speedOverride, screens, lost, undo } = await api.libraryPerScreen(path, on);
    set(undoOf(undo));
    get().patchLibraryItem(path, { volumeOverride, speedOverride, screens });
    const title = get().libraryItems.find((i) => i.videoPath === path)?.title ?? "";
    if (lost) get().tell(`Same everywhere: ${title}. Undo brings back what its other screens had.`, { error: false, hold: true });
  },
  itemChangedByBackend(path, partial) {
    itemsEdited.note(path, partial, libraryGen);
    const p = (i: LibraryItem) => (i.videoPath === path ? { ...i, ...partial } : i);
    set((s) => ({ libraryItems: s.libraryItems.map(p) }));
  },
  async applyItem(path, browse = false, on) {
    // an item that can't play (a preset: its base scene gone; any scene while the scene renderer is missing) plays nothing:
    // the status line says why (the card, Enter and the sidebar's picture alike). Guard: probe-sidebar lib:preset:needsBase,
    // lib:scenesBlocked
    const it = get().libraryItems.find((i) => i.videoPath === path);
    // an empty download being fetched again plays once it is whole, as a Browse card under way does, and a preset whose
    // download waits for its base once that is in, a library read that has the base already or not. Guard: probe-libops
    // browse:redownload, browse:dlThenApply:base, browse:dlThenApply:baseRead
    const again = it?.downloadIncomplete && it.workshopId ? dlRuns[steamPageUrl(it.workshopId)] : Object.values(dlRuns).find((r) => r.baseOf === path);
    if (it && again) {
      applyAfter(get, again, on ?? get().selected, it.title);
      return;
    }
    const why = it ? unplayableReasonOf(it, get().scenesBlocked) : null;
    if (it) get().dismissFailed(failKeyOf(it)); // asked again: the last try's failure goes, as with its Retry
    if (it && why) {
      get().tell(cantPlay(it.title, why), { not: browse ? "browse" : undefined });
      // asked on Browse, which has no line: its card says it (the sidebar's own notice does already)
      if (browse) get().failItem(failKeyOf(it), cantPlay("it", why), () => { void get().applyItem(path, true); }, true);
      return;
    }
    // most recent wins: on a screen it gets the wallpaper as its own, on All every screen follows All again.
    // Guard: probe-screens screens:apply:screen, screens:apply:all
    const target = on ?? get().selected, mine = ++applies;
    // a scene on a screen (or on All with one) whose popover has scenes off: nothing is sent. Guard: probe-screens screens:pop:scenes
    const off = it && (it.isScene || it.isPreset) ? scenesOff({ screens: get().screens, selected: target }) : null;
    if (off) {
      get().tell(off, { not: browse ? "browse" : undefined });
      if (browse) get().failItem(failKeyOf(it!), off, () => { void get().applyItem(path, true); });
      return;
    }
    const covers = edits.taking(target);
    askedFor(target);
    // API: 409 with why not ("Left doesn't allow scenes")
    try { await edits.saved(target); await api.apply(path, target); } // the edits before it first, as in startPlay
    catch (e) {
      const said = (e as Error).message;
      get().tell(said, { not: browse && it ? "browse" : undefined });
      if (browse && it) get().failItem(failKeyOf(it), said, () => { void get().applyItem(path, true); });
      return;
    }
    covers();
    if (mine === applies) tookOver(get, set, target, target === "all" ? { all: path } : { ...get().playingBy, [target]: path });
    const t = get().libraryItems.find((i) => i.videoPath === path)?.title ?? (path.split("/").pop() ?? "").replace(/\.[^.]+$/, "");
    get().setStatus(`Applied: ${t}`);
  },
  async trashItems(items) {
    if (items.length === 0) return [];
    for (const i of items) get().dismissFailed(failKeyOf(i));
    // Guard: probe-hidden undo:heldReads, undo:readFails, bar:failed
    return removeItems(items, () => api.trash(items), (e) => removalFailed(get, "delete", items, e, (i) => { void get().trashItems([i]); }), (r, { done, gone, failed }) => {
      set(undoOf(r.undo));
      set(cardsOff(get, (i) => gone.has(i.videoPath), r.undo));
      // held: a playing item's delete switches the wallpaper, and the now-playing line would replace the words at once
      if (done.length) get().tell(done.length > 1 ? `Deleted ${done.length} wallpapers` : `Deleted: ${done[0].title}`, { error: false, hold: true });
      if (failed.length) { get().setError(notRemoved(failed)); failRemoval(get, items, failed, (i) => { void get().trashItems([i]); }); }
      rereadLibrary(get);
    });
  },
  async undo() {
    let r;
    // an edit made just before is saved first, or nothing is undone: saved after the Undo, its list would be without what came back
    try { r = await bars.undo(() => api.undo()); }
    catch (e) { // said where a refused one is, below. Guard: probe-hidden bar:failed
      const why = `Couldn't undo: ${whyFailed(e)}`;
      get().setStatus(why, true, true); get().notify("undo", why, 6000, true);
      return;
    }
    set(undoOf(r.undo));
    if (r.failed?.length) get().setError(notRestored(r.failed)); // what did come back is said and shown below
    // why not: the Library's line, and under the button itself on the other tabs. Guard: probe-libops notice:undo
    if (!r.ok) { if (r.message) { get().setStatus(r.message); if (!r.failed?.length) get().notify("undo", r.message, 6000, true); } return; }
    // a saved playlist's delete undone: it is listed again, and the bar that was saved as it has its name back
    if (r.kind === "playlist") {
      get().tell(`Restored playlist "${r.title ?? ""}"`, { error: false });
      const [names] = await Promise.all([api.playlistNames().catch(() => null), get().syncPlaylist()]);
      if (names) set({ playlistNames: names });
      return;
    }
    // "Same everywhere" undone: its values come with the backend's library-item-changed
    if (r.kind === "screens") { get().tell(`Set per screen again: ${r.title ?? ""}`, { error: false }); return; }
    unsubAsked.clear(); // what comes back is no longer being unsubscribed
    // a Hide's Undo: its cards come back into their grid (nothing came back into the library). Guard: probe-hidden hide:lib
    if (r.kind === "hide") {
      const h = await api.hidden().catch(() => null);
      if (h) get().setHidden(h);
      get().tell(r.count > 1 ? `Unhidden: ${wallpapers(r.count)}` : `Unhidden: ${r.title ?? ""}`, { error: false });
      return;
    }
    get().tell(r.count > 1 ? `Restored ${r.count} wallpapers` : `Restored: ${r.title ?? ""}`, { error: false, hold: true }); // as trashItems
    set(cardsBack(get, r.paths ?? [], r.undo));
    rereadLibrary(get);
    await get().syncPlaylist();
  },
  // the bars' own unsaved edits go out first, as before an Undo: saved after it, they would be without what came back. What the
  // answer says is the dialog's to show (components/TrashDialog.tsx); a failed request throws to it
  async restoreTrashed(ids, playlists) {
    const r = await bars.restore(() => api.restoreTrashed(ids, playlists));
    set(undoOf(r.undo));
    if (r.restored.length) {
      unsubAsked.clear(); // as undo
      rereadLibrary(get);
    }
    if (r.restored.length || r.restoredPlaylists.length) {
      const [names] = await Promise.all([r.restoredPlaylists.length ? api.playlistNames().catch(() => null) : null, get().syncPlaylist()]);
      if (names) set({ playlistNames: names }); // as undo
    }
    return r;
  },
  setLibQuery(q) { set({ libQuery: q }); },
  setLibSort(i) { set({ libSort: i }); LS.set("libSort", i); },

  // ---- playlist ----
  barTarget() { return effectiveTarget(get().screens, get().selected); },
  async syncPlaylist() { await bars.sync(); }, // Guard: probe-plbar bar:heldRead, bar:waitingEdit, bar:oldRead
  inPlaylist(path) { return get().playlist.includes(path); },
  toggleInPlaylist(path) {
    const p = get().playlist;
    set({ playlist: p.includes(path) ? p.filter((x) => x !== path) : [...p, path] });
    bars.edited();
  },
  removeFromPlaylist(path) { set({ playlist: get().playlist.filter((x) => x !== path) }); bars.edited(); },
  reorderPlaylist(from, to) {
    const p = [...get().playlist]; const [m] = p.splice(from, 1); p.splice(to, 0, m);
    set({ playlist: p }); bars.edited();
  },
  // the selection's bar, on the selection: a screen following All gets a copy of All's list as its own. Pressed before the
  // picked screen's list is here, Play plays that list all the same; an item is another bar's then, so its click does nothing
  async playPlaylist() {
    const target = get().selected, of = get().barTarget(), empty = "Playlist is empty";
    if (get().barOf === of && get().playlist.length === 0) { get().setStatus(empty); return; }
    await startPlay(get, set, target, async () => {
      const bar = await bars.barFor(of).catch(() => { throw new Error("Couldn't read the playlist"); });
      return bar.videoPaths.length ? api.playPlaylist(bar.videoPaths, bar.settings ?? DEFAULT_PS, target, of) : { message: empty };
    });
  },
  async playOnScreen(id, name) {
    const newest = askedFor(id);
    await edits.saved(id); // a return to All still on its way goes first
    let of = id; // whose bar the list is
    const bar = await (name === null ? bars.barFor(id).then((b) => (b.videoPaths.length ? b : bars.barFor(of = "all"))) : api.loadPlaylist(name)).catch(() => null);
    if (!newest()) return;
    const why = !bar ? "Couldn't read the playlist" : !bar.videoPaths.length ? "That playlist is empty" : "";
    get().notify("screen", "");
    if (why) sayOnScreen(why);
    if (!bar || why) return;
    // in its own bar, name and all, before it plays: the backend goes on under the name that bar has
    if (name !== null) {
      bars.put(id, { videoPaths: bar.videoPaths, settings: bar.settings, name });
      try { await bars.saved(); } catch (e) { sayOnScreen(`Couldn't play "${name}": ${whyFailed(e)}`); return; }
      if (!newest()) return;
    }
    await startPlay(get, set, id, () => api.playPlaylist(bar.videoPaths, bar.settings ?? DEFAULT_PS, id, of), sayOnScreen);
  },
  async playFrom(index) {
    const { playlist, playlistSettings, selected: target, barOf } = get();
    if (barOf !== get().barTarget()) return;
    await startPlay(get, set, target, () => api.playFrom(playlist, index, playlistSettings, target, barOf));
  },
  setPlaylistSettings(p) {
    const ps = { ...get().playlistSettings, ...p };
    ps.maxPlaySeconds = maxOverMin(ps.switchWhenVideoEnds, ps.intervalSeconds ?? 0, ps.maxPlaySeconds ?? 0);
    set({ playlistSettings: ps }); bars.edited(false);
    if (get().playingPath) get().refreshPlayingStatus();
  },
  async savePlaylistAs(name) {
    const at = bars.here();
    // the dialog has closed: one that fails is said, or the user believes the playlist is kept. Guard: probe-plbar dialog:saveFails
    try { await api.savePlaylist(name, { videoPaths: get().playlist, settings: get().playlistSettings, name }, at.of); }
    catch (e) { get().tell(`Couldn't save the playlist "${name}": ${whyFailed(e)}`); return; }
    // the bar is that playlist now: said to the backend too (the tray, a restore, a rename or delete of it follow the name)
    bars.name(at, name);
    const names = await api.playlistNames().catch(() => null);
    set({ playlistNames: names ?? [...new Set([...get().playlistNames, name])] });
    get().setStatus(`Saved playlist "${name}"`);
  },
  // Load Playlist's delete and rename. The bar's own saves go first, waiting or on their way: landing after, one would name the
  // bar as before; with one that can't be saved nothing is done. A refused one throws the backend's words, for the
  // dialog. Guard: matrix plDelete, plRename; probe-plbar dialog:*
  async deletePlaylist(name) {
    await sayRefused(get, `delete the playlist "${name}"`, bars.saved());
    set(undoOf((await sayRefused(get, `delete the playlist "${name}"`, api.deletePlaylist(name))).undo)); // as trashItems
    const [names] = await Promise.all([api.playlistNames().catch(() => null), get().syncPlaylist()]);
    set({ playlistNames: names ?? get().playlistNames.filter((n) => n !== name) });
    get().setStatus(`Deleted playlist "${name}"`);
  },
  async renamePlaylist(name, newName) {
    await sayRefused(get, `rename the playlist "${name}"`, bars.saved());
    const now = (await sayRefused(get, `rename the playlist "${name}"`, api.renamePlaylist(name, newName))).name;
    const [names] = await Promise.all([api.playlistNames().catch(() => null), get().syncPlaylist()]);
    const rows = { ...get().playlistRows, [now]: playlistRowKey(get().playlistRows, name) };
    if (now !== name) delete rows[name];
    set({ playlistNames: names ?? get().playlistNames.map((n) => (n === name ? now : n)), playlistRows: rows });
    if (now !== name) get().setStatus(`Renamed playlist "${name}" to "${now}"`);
  },
  async loadNamedPlaylist(name) {
    const of = get().barOf;
    let p: Awaited<ReturnType<typeof api.loadPlaylist>>;
    try { p = await api.loadPlaylist(name); }
    catch (e) { get().tell(`Couldn't load the playlist "${name}": ${whyFailed(e)}`); return; }
    // gone since the list was read (deleted in another window), or its file can't be read. Guard: probe-plbar dialog:loadGone
    if (!p) {
      const names = await api.playlistNames().catch(() => null);
      if (names) set({ playlistNames: names });
      get().tell(names && !names.includes(name) ? `The playlist "${name}" isn't saved any more` : `Couldn't read the playlist "${name}"`);
      return;
    }
    bars.put(of, { videoPaths: p.videoPaths, settings: p.settings, name });
    get().setStatus(`Loaded playlist "${name}" (${p.videoPaths.length} wallpapers)`);
  },

  // ---- settings ----
  // API: `settings-changed` — the backend changed settings itself (a keybind's volume-up/down). Every UI
  // save posts the whole object, so the store must hold the new values or the next save reverts them.
  mergeSettings(p) {
    set({ settings: { ...(get().settings ?? {}), ...p } });
    if (get().playingPath) get().refreshPlayingStatus();
  },
  setSetting(key, value) {
    const s: SavedSettings = { ...(get().settings ?? {}), [key]: value };
    if (["globalSwitchWhenVideoEnds", "globalIntervalSeconds", "globalMaxPlaySeconds"].includes(key))
      s.globalMaxPlaySeconds = maxOverMin((s.globalSwitchWhenVideoEnds as boolean | undefined) ?? true,
        (s.globalIntervalSeconds as number | undefined) ?? 0, (s.globalMaxPlaySeconds as number | undefined) ?? 0);
    set({ settings: s });
    clearTimeout(settingsTimer); settingsSavePending = true;
    // saves what the store holds THEN (not this snapshot): a backend change merged meanwhile survives
    settingsTimer = setTimeout(() => { settingsSavePending = false; api.saveSettings(get().settings ?? s).catch(() => {}); }, 250);
    // vol/loop/speed/rotation changes refresh the now-playing line live
    if (get().playingPath && ["volume", "noAudio", "speed", "globalSwitchWhenVideoEnds", "globalIntervalSeconds", "globalMaxPlaySeconds",
      "globalSeparateSceneTiming", "globalSwitchScenesAfterSeconds"].includes(key))
      get().refreshPlayingStatus();
  },
  seeTip(id) {
    const seen = get().settings?.seenTips;
    if (!get().settings || (Array.isArray(seen) && seen.includes(id))) return;
    get().setSetting("seenTips", [...(Array.isArray(seen) ? seen : []), id]);
  },
  showTipsAgain() { get().setSetting("seenTips", []); },
  // the welcome takes the grid's place: an open item sidebar closes with the grid
  showWelcome(open) { set(open ? { welcomeOpen: true, libFocus: null } : { welcomeOpen: false }); },
  navigate(tab, at) { set((s) => ({ nav: { tab, at, n: (s.nav?.n ?? 0) + 1 } })); },
  async clearLibrary() { await api.libraryClear(); await get().loadLibrary(); get().notify("settings:clearLibrary", "Library cleared"); },
  // what it freed (or that it couldn't) is the cache picker's own note beside its button (views/Settings.tsx CachePicker)
  async clearCache(ids) { try { return await api.clearCache(ids); } catch { return null; } },
  openImport(paths, watch = false) { set({ importAt: { paths, watch } }); },
  closeImport() { set({ importAt: null }); },
  openLink(url = "") { set({ importAt: { paths: [], watch: false, link: url } }); },
  async importLink(url, target, req) {
    // its card's download is under way: that one is the import, and its Cancel stops both. Guard: probe-libops browse:dlThenLink
    const other = dlRuns[target.id];
    if (other) {
      const e = await other.ended;
      if (e && "why" in e) return e.why; // the card and the message of the download said it too
      if (e) get().tell(`Imported: ${e.title}`, { error: false });
      return null;
    }
    const run = dlRuns[target.id] = newRun();
    let end: DlEnd = null;
    set({ downloads: { ...get().downloads, [target.id]: 0 } });
    linkImports.set(target.id, req);
    try {
      const r = await api.importLink(url, run.ctrl.signal);
      if (r.already) get().tell(`Already in your library: ${r.title}`, { error: false });
      else if (r.skipped) get().tell(`Skipped: ${target.title}`, { error: false }); // the Steam to-do's Skip / Stop
      else { await get().loadLibrary(); get().tell(`Imported: ${r.title}`, { error: false }); }
      if (r.videoPath) end = { path: r.videoPath, title: r.title };
      return null;
    } catch (e) {
      if (run.ctrl.signal.aborted) { // its card's Cancel: nothing to say, and a Steam step said last goes
        if (get().importAt !== req) { get().refreshPlayingStatus(); get().notify("screens", ""); }
        return null;
      }
      const why = (e as Error).message || "The link couldn't be imported";
      end = { why };
      if (get().importAt !== req) { get().setError(`Import failed: ${why}`); get().refreshPlayingStatus(); get().notify("screens", ""); }
      return why;
    } finally {
      linkImports.delete(target.id);
      void endRun(get, set, target.id, run, end);
    }
  },

  // ---- steam / workshop ----
  async loadSteam() { const r = await api.steamStatus(); set({ steam: r }); coolFromRead(r); },
  steamCooldown(ms) { applyCooldown(ms, "event"); },
  async startQr() { set({ qrOpen: true, qrPng: null }); await api.qrStart(); },
  async cancelQr() { await api.qrCancel(); set({ qrOpen: false, qrPng: null }); },
  async signoutSteam() { await api.signout(); await get().loadSteam(); },
  // the unsubscribe waits out the backend's Undo window (no drain from here: the backend starts it, the window closed or not)
  async deleteFromSource(items) {
    if (items.length === 0) return;
    for (const i of items) get().dismissFailed(failKeyOf(i));
    // as trashItems. Guard: probe-hidden unsub:undo, unsub:failed, unsub:readFails, unsub:bar, bar:failed
    await removeItems(items, () => api.deleteFromSource(items), (e) => removalFailed(get, "unsubscribe from", items, e, (i) => { void get().deleteFromSource([i]); }), (r, { done, gone, failed }) => {
      set(undoOf(r.undo));
      set(cardsOff(get, (i) => gone.has(i.videoPath), r.undo));
      for (const i of done) if (i.workshopId) {
        const id = i.workshopId; // (it has left the library: a Retry only unsubscribes)
        unsubAsked.set(id, { title: i.title, due: unsubDue(r.unsubscribeInMs), retry: () => { void get().unsubscribeWorkshop(id, i.title); } });
      }
      if (done.length) get().tell(unsubStatus(done.length === 1 ? done[0].title : wallpapers(done.length), done.length, true), { error: false, hold: true });
      if (failed.length) {
        get().setError(notRemoved(failed, items.every((i) => done.includes(i) || !!i.subscribed)));
        failRemoval(get, items, failed, (i) => { void get().deleteFromSource([i]); }, true);
      }
      rereadLibrary(get);
    });
  },
  setQrPng(png) { set({ qrPng: png }); },
  onSignedIn(s) { set({ steam: s, qrOpen: false, qrPng: null, pwLogin: null }); get().notify("steam:signin", "Signed in to Steam"); },
  openPwLogin() { set({ pwLogin: { step: "credentials", hint: null, retry: false, busy: false, error: null } }); },
  async startPwLogin(username, password) {
    set({ pwLogin: { step: "credentials", hint: null, retry: false, busy: true, error: null } });
    try { await api.steamLogin(username, password); } // Steam's next step / the result come over WS
    catch (e) { const p = get().pwLogin; if (p) set({ pwLogin: { ...p, busy: false, error: (e as Error).message } }); }
  },
  async submitPwCode(code) {
    const p0 = get().pwLogin; if (!p0) return;
    set({ pwLogin: { ...p0, busy: true, error: null, retry: false } });
    try { await api.steamLoginCode(code); }
    catch (e) { const p = get().pwLogin; if (p) set({ pwLogin: { ...p, busy: false, error: (e as Error).message } }); }
  },
  async cancelPwLogin() {
    const p = get().pwLogin;
    set({ pwLogin: null });
    if (p && (p.busy || p.step !== "credentials")) await api.steamLoginCancel().catch(() => {});
  },
  // the step Steam asks for (a "wrong code" retry of the same step says so)
  onPwCode(c) { if (get().pwLogin) set({ pwLogin: { step: c.kind, hint: c.hint, retry: c.retry, busy: false, error: null } }); },
  // back to the first step with the error (its password field starts empty: the password is never kept)
  onPwError(message) { if (get().pwLogin) set({ pwLogin: { step: "credentials", hint: null, retry: false, busy: false, error: message } }); },
  setSteamTodo(t) { todoEvents++; set({ steamTodo: t && "finished" in t && t.finished ? null : t }); },
  setLibraryOps(ops) { set({ libraryOps: ops }); },

  openExternal(body) { api.open(body).catch(() => {}); },
  async openOnSteam(workshopId, watch) {
    let ok = false;
    try { ok = (await api.openSteamPage(workshopId, watch)).ok; } catch { /* the backend refused / is away: the browser below */ }
    // the Steam app couldn't be opened: the page in the user's browser (main.js' window-open handler → shell.openExternal)
    if (!ok) window.open(steamPageUrl(workshopId), "_blank", "noreferrer");
  },

  bumpWsState() { set({ wsStateTick: get().wsStateTick + 1 }); },
  setSubProgress(id, p) {
    const next = { ...get().subProgress };
    if (p) next[id] = p; else delete next[id];
    set({ subProgress: next });
  },
  async subscribeWorkshop(id, title) {
    get().dismissFailed(steamPageUrl(id));
    get().setSubProgress(id, { value: 0, status: "Subscribing…" });
    try {
      const r = await api.workshopSubscribe(id, title);
      // the page route: the to-do panel has the step; the Library's line says what to click
      if (r.inSteamTodo) get().setTodoStatus(`${title}: click Subscribe in Steam, then Next`); else get().setStatus(`Subscribed: ${title}`);
      if (r.subscribed) get().setSubProgress(id, null);
    } catch (e) {
      get().setSubProgress(id, null);
      get().tell(`Couldn't subscribe to ${title}: ${(e as Error).message}`, { not: onBrowse(get(), steamPageUrl(id)) });
      get().failItem(steamPageUrl(id), `Couldn't subscribe: ${(e as Error).message}`, () => { void get().subscribeWorkshop(id, title); });
    }
    get().bumpWsState();
  },
  async unsubscribeWorkshop(id, title) {
    const again = () => { void get().unsubscribeWorkshop(id, title); };
    get().dismissFailed(steamPageUrl(id));
    // as deleteFromSource: an item in the library goes to the trash too, every library item of it. Guard: probe-hidden unsub:bar, bar:failed
    await removeItems(get().libraryItems.filter((i) => i.workshopId === id), () => api.workshopUnsubscribe(id, title), (e) => {
      get().tell(`Couldn't unsubscribe from ${title}: ${whyFailed(e)}`, { not: onBrowse(get(), steamPageUrl(id)) });
      get().failItem(steamPageUrl(id), `Couldn't unsubscribe: ${whyFailed(e)}`, again);
    }, (r, { failed }) => {
      const stay = new Set(failed.map((f) => f.videoPath));
      set(undoOf(r.undo));
      if (!failed.length) unsubAsked.set(id, { title, due: unsubDue(r.unsubscribeInMs), retry: again });
      set(cardsOff(get, (i) => i.workshopId === id && !stay.has(i.videoPath), r.undo));
      if (failed.length) { get().setError(notRemoved(failed, true)); get().failItem(steamPageUrl(id), notRemoved(failed, true), again); }
      else get().tell(unsubStatus(title, 1, r.inLibrary), { error: false, hold: true });
      if (r.inLibrary) rereadLibrary(get);
    });
    get().bumpWsState();
  },
  // "Unsubscribe without deleting": the library keeps its copy (the backend copies it out of Steam's folder first)
  async unsubscribeKeepWorkshop(id, title) {
    const again = () => { void get().unsubscribeKeepWorkshop(id, title); };
    get().dismissFailed(steamPageUrl(id));
    try {
      const r = await api.workshopUnsubscribeKeep(id, title);
      unsubAsked.set(id, { title, due: 0, retry: again });
      // held, and before the library read, as trashItems: the Library's own line is rewritten when that page shows again, and a
      // read that fails isn't a failed unsubscribe. Guard: probe-steam steam:sub:keepMenu
      get().tell(r.inLibrary ? `Unsubscribing from ${title}. It stays in your library.` : `Unsubscribing from ${title}`, { error: false, hold: true });
      if (r.inLibrary) rereadLibrary(get);
      return true;
    } catch (e) {
      get().tell(`Couldn't unsubscribe from ${title}: ${whyFailed(e)}`, { not: onBrowse(get(), steamPageUrl(id)) });
      get().failItem(steamPageUrl(id), `Couldn't unsubscribe: ${whyFailed(e)}`, again);
      return false;
    } finally { get().bumpWsState(); }
  },

  // closing re-reads the library (the modal did too: what its edits saved, whatever the optimistic patches missed)
  focusLib(path) {
    const was = get().libFocus; set({ libFocus: path });
    if (path) closeFiltersFor("library");
    if (was && !path) get().loadLibrary().catch(() => {});
  },
  // a card picked from outside the grid (the "go to playing" crosshairs, components/LocateButton.tsx): what a click on it
  // selects — the selection replaced by it, as a plain click does (views/Library.tsx, on libPick) — and its sidebar open,
  // without the click's apply (it is already playing). Guard: probe-sidebar lib:locateSelect
  pickLib(path) { set((s) => ({ libPick: s.libPick + 1 })); get().focusLib(path); },
  focusBrowse(pageUrl) { set({ browseFocus: pageUrl }); if (pageUrl && get().browseScope()) closeFiltersFor("browse"); },
  // the Browse sidebar on `w`: the list's own card when it holds the item, else `w` itself (views/Browse.tsx shows browseExtra
  // while it is the focus). Guard: probe-steam ws:presetBase
  showBrowseItem(w) {
    const own = get().wallpapers.find((x) => x.pageUrl === w.pageUrl || (!!w.workshopId && x.workshopId === w.workshopId));
    if (!own) set({ browseExtra: w });
    get().focusBrowse((own ?? w).pageUrl);
  },
  setPreviewPref(side, k) { set((s) => ({ previewPref: { ...s.previewPref, [side]: k } })); },

  // ---- shared ----
  applyTheme(name) {
    const theme = get().themes.find((t) => t.name === name);
    if (!theme) return;
    applyThemeVars(theme); set({ theme });
    const s = { ...(get().settings ?? {}), theme: name };
    set({ settings: s }); api.saveSettings(s).catch(() => {});
  },
  setScenesBlocked(r) { set({ scenesBlocked: r }); },
  setVramHold(m) {
    holdEvents++;
    if (get().vramHold === m) return;
    const playingLine = get().status === "" || get().status === buildPlayingStatus(get);
    // the line says it for as long as it holds; the other tabs when it starts, until it ends or 8 s
    const was = get().vramHold; set({ vramHold: m });
    if (m && !was) get().notify("screens", m, 8000, true);
    else if (m && get().notices.screens?.text === was) get().notify("screens", m, 8000, true); // its words changed
    else if (!m && was && get().notices.screens?.text === was) get().notify("screens", "");
    if (playingLine) get().refreshPlayingStatus();
  },
  setWallpaperPaused(p) { if (get().wallpaperPaused !== p) set({ wallpaperPaused: p }); },
  // `screen`: the target that changed ("all" when unnamed); a null path naming none stops every screen
  setPlaying(p, screen) {
    const on = p === null && !screen ? "" : screen ?? "all";
    playingEvents++; eventsOn[on] = (eventsOn[on] ?? 0) + 1;
    const at = get().playStartingOn; // (back on All meanwhile: what plays there is All's)
    if (get().playStarting && (!on || on === at || on === effectiveTarget(get().screens, at))) playStarting(set, false);
    set(playingPatch(get(), p === null && !screen ? {} : { ...get().playingBy, [screen ?? "all"]: p }));
    get().refreshPlayingStatus();
  },
  select(target) {
    if (target === get().picked) return;
    set({ picked: target, ...playingPatch({ screens: get().screens, picked: target }, get().playingBy) });
    get().refreshPlayingStatus();
    // kept across restarts, once the user has stopped turning the carousel
    clearTimeout(pickTimer);
    pickTimer = setTimeout(() => { api.pickScreen(target).catch(() => {}); }, 250);
  },
  patchScreen(id, patch, how) {
    // a field the closing popover of an unplugged screen, or one just back on All or in the one picture, gives up its focus with:
    // nothing to save there
    const x = get().screens?.screens.find((s) => s.id === id);
    if (x && ((!x.connected && !("x" in patch)) || (x.follows && ["volume", "muted", "speed", "fpsCap"].some((f) => f in patch)) || (x.part && "sceneFps" in patch))) return;
    if ("follow" in patch) { applies++; askedFor(id); } // newer than an apply still on its way
    edits.edit(id, patch, how);
  },
  setScreens(sent, read) {
    if (!read) screensEvents++;
    const v = edits.over(sent);
    // what each screen with its own wallpaper shows: the view is computed from the player's own state when sent
    const by = { ...get().playingBy };
    const newer = !read || read.playing;
    for (const x of v.screens) if (x.connected && !x.follows && (newer || !(x.id in by))) by[x.id] = x.playing;
    // All's is null in a page read while no screen followed it: a screen back on All has it again, with no wallpaper-changed
    if (newer) by.all ??= v.allPlaying;
    const picked = pickedIn(v, get().picked);
    pickedRead = true;
    const at = get().playStartingOn, was = get().screens;
    set({ screens: v, picked, ...playingPatch({ screens: v, picked }, by) });
    // the screen a Play was pressed for went back on All: no event of its own comes any more
    if (get().playStarting && at !== "all" && effectiveTarget(was, at) === at && effectiveTarget(v, at) !== at) playStarting(set, false);
    if (get().statusPlaying) get().refreshPlayingStatus(); // the line names each screen
  },
  // Transient status message for 5s, then revert to the now-playing line.
  // `hold`: a notice the now-playing line mustn't replace before its 5 s are up (the switch it caused lands right after it)
  setStatus(s, timed = true, hold = false) {
    clearTimeout(statusTimer);
    set({ status: s, statusPlaying: false });
    statusHeldUntil = hold && timed && s ? Date.now() + 5000 : 0;
    if (timed && s) statusTimer = setTimeout(() => { statusHeldUntil = 0; if (get().status === s) set({ status: buildPlayingStatus(get), statusPlaying: true }); }, 5000);
  },
  // what to click in the Steam app: up as long as the Steam to-do is open (the subscriber below ends it), a message's 5 s
  // with none
  setTodoStatus(s) { get().setStatus(s, !get().steamTodo); todoWords = s; },
  tell(text, { error = true, not, hold = error } = {}) {
    get().setStatus(text, true, hold);
    get().notify("screens", text, error ? 8000 : 5000, error, not);
  },
  notify(slot, text, ms = 4000, error = false, not) {
    if (text && (slot === "undo" || slot === "screens")) get().notify(slot === "undo" ? "screens" : "undo", ""); // they hang side by side
    clearTimeout(noticeTimers[slot]);
    if (!text) { if (get().notices[slot]) { const n = { ...get().notices }; delete n[slot]; set({ notices: n }); } return; }
    set({ notices: { ...get().notices, [slot]: { text, key: ++noticeKey, error, not } } });
    if (ms > 0) noticeTimers[slot] = setTimeout(() => { const n = { ...get().notices }; delete n[slot]; set({ notices: n }); }, ms);
  },
  // Persistent "now playing" line (no auto-clear) — after a held notice's time is up (its own timer then shows it)
  refreshPlayingStatus() { if (Date.now() < statusHeldUntil) return; clearTimeout(statusTimer); set({ status: buildPlayingStatus(get), statusPlaying: true }); },
}));

// A step to take in Steam leaves the Library's line with its to-do, however that ended (its event, a resync), unless a newer
// message replaced it; one said just before its to-do's event arrived is held from then on. Guard: probe-steam steam:todoWords
useStore.subscribe((s, was) => {
  if (!s.steamTodo === !was.steamTodo || s.statusPlaying || s.status !== todoWords) return;
  if (s.steamTodo) clearTimeout(statusTimer); else s.refreshPlayingStatus();
});

// Preset is offered only while presets can play (presetsOn). When they stop (scene support off) a Preset
// left ticked or hidden leaves every filter — behind a row that's gone it would keep the Workshop listing nothing (the backend
// sends no request for it) — and a scene's presets list goes back to the whole Workshop. Settings not read yet decide
// nothing. Guard: probe-filters filter:preset:cleared
let presetsWere: boolean | null = null;
useStore.subscribe((s) => {
  if (!s.settings) return;
  const on = presetsOn(s.settings);
  if (on === presetsWere) return;
  presetsWere = on;
  if (on) return;
  const st = useStore.getState();
  for (const scope of ["workshop", "weLocal", "library"] as const) {
    const f = filterOf(st, scope);
    if (f.include.includes(PRESET_TAG) || f.exclude.includes(PRESET_TAG))
      st.setFilterIn(scope, { include: f.include.filter((t) => t !== PRESET_TAG), exclude: f.exclude.filter((t) => t !== PRESET_TAG) });
  }
  if (useStore.getState().wsList?.kind === "presets") st.setWsList(null);
});

// Browse's sources follow Settings' switches live: the Sources section's rows join and leave from the store's settings
// (sourceShown) through usePresence. A source switched on joins ticked (the user just asked for it), one that needs a key of
// the user's own (onByDefault false) unticked; one switched off (or whose own condition stops) leaves the view, and the grid
// merges what is left (its tick kept for when it comes back). Left with no ticked source shown, Browse ticks the first one
// still shown, as a fresh install starts. The first read decides nothing here: readBackend picks the ticks then. In a microtask: a settings
// change lands inside the caller's own set. Guard: probe-settings sources:live, sources:none, probe-filters src:join
let shownWere: string[] | null = null;
useStore.subscribe((s) => {
  if (!s.sources.length) return;
  const shown = shownSources(s).map((x) => x.name);
  if (shownWere && shown.join("\n") === shownWere.join("\n")) return;
  const was = shownWere;
  shownWere = shown;
  if (!was) return;
  const joined = shown.filter((n) => !was.includes(n)), left = was.filter((n) => !shown.includes(n));
  queueMicrotask(() => {
    const st = useStore.getState();
    const add = joined.filter((n) => !st.browseOn.includes(n) && st.sources.find((x) => x.name === n)?.onByDefault);
    if (left.length && !st.tickedSources().length && shown.length && !add.length) add.push(shown[0]);
    if (add.length) { const on = [...st.browseOn, ...add]; useStore.setState({ browseOn: on }); LS.set("browseOn", on); }
    const inView = (n: string) => st.viewSources().some((x) => x.name === n) || add.includes(n);
    // (one back with its tick kept is in the view again too: its cards have to come, and the list asked without it asks no more
    // pages (askPages))
    if (!joined.some(inView) && !add.length && !left.some((n) => st.browseOn.includes(n) || inView(n))) return;
    if (left.some((n) => st.sources.find((x) => x.name === n)?.supportsTagFilter)) { nextListGen(); useStore.setState({ wsList: null, wsListNote: null }); }
    if (!useStore.getState().viewSources().length && useStore.getState().filterDrawer === "browse") useStore.setState({ filterDrawer: null });
    useStore.setState({ browseFocus: null });
    void useStore.getState().reload({ recent: true });
  });
});

// A local set starts or ends with whatever flips localSetOn(): a Yours row, a sign-in or sign-out (Favourites counts only while
// usable), Steam turning the sign-in down, a resync, a source switch. Each flip reloads: the set itself (no request; its
// favourites read if not yet) or the Workshop's pages again. In a microtask, and only when nothing reloaded since the flip: a
// source switch reloads itself, and a debounced filter reload still pending would ask a second time.
// Guard: probe-steam yours:combos, yours:noScan, yours:signFlip
// The Hidden row's ✓ on Browse's source is a view of its own the same way (reload shows it, or the source's list again).
// Guard: probe-hidden hide:filter
let localWas = 0;
useStore.subscribe((s) => {
  const on = s.hiddenViewOn() ? 2 : s.localSetOn() ? 1 : 0;
  if (on === localWas) return;
  localWas = on;
  const gen = browseGen;
  queueMicrotask(() => { if (gen !== browseGen) return; clearTimeout(filterTimer); useStore.getState().reload({ fresh: ownsWorkshop }); });
});

// The favourites are one account's: when the usable sign-in changes (signed out, Steam turning it down, another account),
// the copy held goes at once and a read on its way is dropped (favEpoch), so no account sees another's favourites for a
// frame; signed in with a Favourites row on, it reads its own (sync=open). Steam's status read for the first time is no
// change: the page's first reads ask for the favourites themselves. Guard: probe-steam yours:signOut
let favAccount: string | null | undefined; // undefined = Steam's status not known yet
useStore.subscribe((s) => {
  if (s.steam === null) return;
  const acct = favoritesUsable(s.steam) ? s.steam.accountName : null;
  if (acct === favAccount) return;
  const first = favAccount === undefined;
  favAccount = acct;
  if (first) return;
  favEpoch++;
  if (s.wsFavs) useStore.setState({ wsFavs: null });
  if (favoritesWanted(useStore.getState())) useStore.getState().loadFavorites("open");
});

// Steam's cooldown on this page's clock, from the backend's `cooldownMs` only: its `steam-cooldown` event (sent in order as
// the cooldown starts, grows or ends), a `/steam/status` read (readBackend, loadSteam: coolFromRead) and a 429's body
// (noteSteamRefusal). The end is set from it, a timer ends it, and its end asks again what it skipped: Browse's list here,
// the sidebar's and the Author field's reads in their own components (steamCoolEnds). A read asked before the last change is
// older news and changes nothing (a status read held while the page reconnected must not end a cooldown that began
// meanwhile); what it says is counted from when it was answered, not when the store took it. A refusal only ever moves the
// end later. Guard: probe-steam cool:*, cool:stale, cool:end
let coolTimer: ReturnType<typeof setTimeout> | undefined, coolTick: ReturnType<typeof setTimeout> | undefined;
let coolChangedAt = 0;
function applyCooldown(ms: number, kind: "event" | "read" | "refusal", asked = Date.now()) {
  if (kind === "read" && asked < coolChangedAt) return;
  // the backend's event is the newest word even when it changes nothing here (an end the page never saw begin): a read
  // asked before it is older news
  if (kind === "event") coolChangedAt = Date.now();
  const was = useStore.getState().steamCoolUntil;
  if (ms <= 0) { if (was && kind !== "refusal") endCooldown(); return; }
  const until = Date.now() + ms;
  if (was && (kind === "refusal" ? until <= was + 1000 : Math.abs(until - was) < 1000)) return; // the same end: nothing re-renders
  coolChangedAt = Date.now();
  useStore.setState({ steamCoolUntil: until });
  clearTimeout(coolTimer);
  coolTimer = setTimeout(endCooldown, ms);
  tickCooldown();
}
// a `/steam/status` read (api.steamStatus stamps when it was asked and answered)
function coolFromRead(r: { cooldownMs?: number; cooldownAsked?: number; cooldownAt?: number } | null | undefined) {
  if (typeof r?.cooldownMs !== "number") return;
  const at = r.cooldownAt ?? Date.now();
  applyCooldown(r.cooldownMs - (Date.now() - at), "read", r.cooldownAsked ?? at);
}
// whole minutes from 90 s up (rounded, the way "back in 2 min" is said), seconds under that
const coolWords = (left: number) => (left > 90_000 ? `${Math.round(left / 60_000)} min` : `${Math.max(1, Math.ceil(left / 1000))} s`);
// the words now, and a timer for the moment they change next: a minute count turns at its half minute (down to 90 s), a
// second count each second
function tickCooldown() {
  clearTimeout(coolTick);
  const until = useStore.getState().steamCoolUntil, left = until - Date.now();
  if (!until || left <= 0) return;
  const w = coolWords(left);
  if (w !== useStore.getState().steamCoolLeft) useStore.setState({ steamCoolLeft: w });
  const at = left > 90_000 ? Math.max(90_000, (Math.round(left / 60_000) - 0.5) * 60_000) : (Math.ceil(left / 1000) - 1) * 1000;
  coolTick = setTimeout(tickCooldown, Math.max(20, left - at + 5));
}
function endCooldown() {
  clearTimeout(coolTimer); clearTimeout(coolTick);
  const st = useStore.getState();
  if (!st.steamCoolUntil) return;
  coolChangedAt = Date.now();
  const redo = st.browseCooled;
  useStore.setState({ steamCoolUntil: 0, steamCoolEnds: st.steamCoolEnds + 1 });
  // the pages the cooldown refused are asked again (the Workshop's; the other sources' pages stayed)
  if (redo) st.retryCooled();
}

// Format an interval (e.g. "1h 30m", "45s").
function fmtInterval(total: number): string {
  const p: string[] = []; const h = Math.floor(total / 3600), m = Math.floor((total % 3600) / 60), s = total % 60;
  if (h) p.push(`${h}h`); if (m) p.push(`${m}m`); if (s || !p.length) p.push(`${s}s`);
  return p.join(" ");
}
// Now-playing line — playlist/wallpaper • Vol% • Loop • speed×; while the low-VRAM hold holds, its notice first (it stays
// up as long as the hold does, whatever plays). Guard: probe-matrix vram:held
function buildPlayingStatus(get: () => State): string {
  const st = get();
  const line = playingLineOf(st);
  return st.vramHold ? (line ? `${st.vramHold} • ${line}` : st.vramHold) : line;
}
// With several screens the line says what each shows, in the carousel's order (one following All shows All's): "Left · Tidal
// Glass · Right · Night Train", or "All · Tidal Glass" while every one follows. Guard: probe-screens screens:status:perScreen
function screensLineOf(st: State, used: ScreenView[]): string {
  const part = (who: string, target: string) => {
    const p = st.playingBy[target];
    return `${who} · ${p ? titleOf(st, p) : "nothing"}${p && loopsOn(st.screens, target) ? LOOPING : ""}`;
  };
  if (used.every((x) => x.follows)) return st.playingBy.all ? part("All", "all") : "";
  const on = used.map((x) => effectiveTarget(st.screens, x.id));
  return on.some((t) => st.playingBy[t]) ? used.map((x, i) => part(x.name, on[i])).join(" · ") : "";
}
const LOOPING = ", looping this one (toggle-loop-current)";
const titleOf = (st: State, p: string) => st.libraryItems.find((i) => i.videoPath === p)?.title ?? (p.split("/").pop() ?? "").replace(/\.[^.]+$/, "");
function playingLineOf(st: State): string {
  const used = usedScreens(st.screens);
  if (used.length > 1) return screensLineOf(st, used);
  if (!st.playingPath) return "";
  const set = st.settings ?? {};
  const parts: string[] = [];
  const pl = st.playlist, ps = st.playlistSettings;
  const inPl = pl.length > 1 && pl.includes(st.playingPath);
  const advance = ps.overrideGlobalSettings ? ps.switchWhenVideoEnds : ((set.globalSwitchWhenVideoEnds as boolean) ?? true);
  const interval = ps.overrideGlobalSettings ? ps.intervalSeconds : ((set.globalIntervalSeconds as number) ?? 0);
  const maxPlay = ps.overrideGlobalSettings ? ps.maxPlaySeconds : ((set.globalMaxPlaySeconds as number) ?? 0);
  const sepScenes = ps.overrideGlobalSettings ? (ps.separateSceneTiming ?? true) : ((set.globalSeparateSceneTiming as boolean) ?? true);
  const scenesAfter = ps.overrideGlobalSettings ? (ps.switchScenesAfterSeconds ?? 1800) : ((set.globalSwitchScenesAfterSeconds as number) ?? 1800);
  const shuffle = ps.order === 1;
  const cur = titleOf(st, st.playingPath);
  if (inPl) {
    // advance-on-end: the interval is the minimum play time (player-adapter.md § Rotation)
    let desc = advance
      ? `${pl.length} wallpapers, on video end${interval > 0 ? `, at least ${fmtInterval(interval)}` : ""}${maxPlay > 0 ? `, at most ${fmtInterval(maxPlay)}` : ""}`
        + (sepScenes ? `, scenes after ${fmtInterval(scenesAfter)}` : "")
      : `${pl.length} wallpapers, every ${fmtInterval(interval)}`;
    if (shuffle) desc += " (shuffled)";
    if (keptShown(st)) desc += LOOPING;
    if (cur) desc += ` → ${cur}`;
    parts.push(desc);
  } else if (cur) {
    parts.push(cur);
  }
  const vol = (set.volume as number) ?? 100;
  parts.push(set.noAudio ? `Vol ${vol}% (muted)` : `Vol ${vol}%`);
  parts.push("Loop");
  const spd = (set.speed as number) ?? 1;
  if (Math.abs(spd - 1) > 0.01) parts.push(`${spd}×`);
  return parts.join(" • ");
}

// A saved playlist's row key in Load Playlist: its name, or the one a rename kept for it. A name saved again after its first
// playlist was renamed gets one of its own (a name holds no "/").
export function playlistRowKey(rows: Record<string, string>, name: string): string {
  if (rows[name] !== undefined) return rows[name];
  const taken = new Set(Object.values(rows));
  let key = name;
  while (taken.has(key)) key += "/new";
  return key;
}

// A delete or rename of a saved playlist that was refused or failed: said beside the dialog too, which may be closed by now,
// the user on another tab. Guard: probe-plbar dialog:elsewhere
async function sayRefused<T>(get: () => State, what: string, asked: Promise<T>): Promise<T> {
  try { return await asked; }
  catch (e) {
    get().tell(!(e instanceof ApiError) ? `Couldn't ${what}: Liascape's backend isn't answering.`
      : e.message.startsWith("/") ? `Couldn't ${what}: the backend answered ${e.status}.` : e.message);
    throw e;
  }
}

// a backend that takes a save of the bar and never answers counts as away after this long, or every action that waits for the
// save would hang
const BAR_SAVE_MS = 10_000;
// whether the list the bar holds came whole (the first one read, another screen's or another playlist's), rather than from an
// edit of the one shown, made here, in another window or from the tray (components/PlaylistToggle.tsx)
let barRead = false, broughtList: string[] | null = null;
export const playlistBrought = () => useStore.getState().playlist === broughtList;
// the playlist bar's reads and saves, each for the bar it was made for (store/playlistBar.ts)
const bars = playlistBars({
  target: () => useStore.getState().barTarget(),
  shown: () => { const s = useStore.getState(); return { of: s.barOf, videoPaths: s.playlist, settings: s.playlistSettings, name: s.playlistName }; },
  show: (b) => {
    const s = useStore.getState();
    if (!barRead || b.of !== s.barOf || (b.name || "") !== (s.playlistName || "")) broughtList = b.videoPaths;
    barRead = true;
    useStore.setState({ barOf: b.of, playlist: b.videoPaths, playlistSettings: b.settings ?? DEFAULT_PS, playlistName: b.name });
    if (b.of !== s.barOf && s.statusPlaying) s.refreshPlayingStatus(); // with one screen the line tells of the list
  },
  read: (of) => api.playlistState(of),
  save: (of, { settings, ...b }) => api.savePlaylistState(settings === undefined ? b : { ...b, settings: settings ?? DEFAULT_PS }, of, AbortSignal.timeout(BAR_SAVE_MS)),
  failed: (e, kept) => useStore.getState().tell(kept ? `Playlist change not saved yet: ${whyFailed(e)}. Trying again.` : `Couldn't save the playlist change: ${whyFailed(e)}`),
});
// the settings popover's edits, each for the screen it was made on (store/screenEdits.ts)
const edits = screenEdits({
  save: (id, p) => api.patchScreen(id, p),
  saveAll: (p) => api.patchScreensAll(p),
  preview: (id, v) => api.preview({ ...v, screen: id }),
  show: () => {
    const s = useStore.getState(), screens = s.screens && edits.over(s.screens);
    useStore.setState({ screens, ...playingPatch({ screens, picked: s.picked }, s.playingBy) });
    if (s.statusPlaying) s.refreshPlayingStatus(); // the line names each screen
  },
  // why; and what holds, back from the backend
  refused: (_, why) => {
    sayOnScreen(why);
    const q = askScreens();
    q.reply.then((v) => { if (q.take()) useStore.getState().setScreens(v, { playing: false }); }, () => {});
  },
});
// The bar goes where the selection does, whatever moved it: a pick, an unplug or a replug, a screen given its own or back on
// All, here or elsewhere. After the change's own task, so a pass that brings the bar too (readBackend) needs no second read.
// Guard: probe-screens screens:bar:unplugged, screens:bar:single
useStore.subscribe((s, was) => { if (s.screens !== was.screens || s.selected !== was.selected) queueMicrotask(() => { void bars.follow(); }); });

// How long the first reads may take before the backend counts as down. A slow start answers well inside it (.NET's first
// run: the JIT, a big library's index read from a cold or spinning disk, a few seconds; the probe holds a read 10 s and
// still sees the cards). A down backend (crashed, not started, its port refused while init retries) never answers, and
// past this the window's opening would only be a logo with no way out: the Library shows the error with Retry instead,
// and init keeps trying meanwhile. Counted from init, so the app's own code loading (seconds under Vite's dev server)
// doesn't use it up. Guard: probe-intro intro:wait:10s, intro:dead
const BACKEND_DOWN_MS = 15000;
// the last library a read answered with, as soon as it answers (readBackend applies it once what its cards need is in)
let libraryAnswer: LibraryItem[] | null = null;
// Retry on the hidden cards' failed read: one at a time, how many failed, and how long one is out before the page says so
let retryingHidden = false, hiddenRetries = 0;
const HIDDEN_RETRY_SAY_MS = 300;
let startingHiddenOver = false;
const damagedOf = (e: unknown) => (e instanceof HiddenUnreadError ? e.damaged : null);
// Library reads in the order they were asked: one asked before the newest shown answers too late to show (a read held up
// since a delete would take the item its Undo brought back off the page again). Guard: probe-hidden undo:heldReads
let libraryGen = 0, libraryShown = 0;
const itemsEdited = itemEdits(); // the items' changes a read may not know yet
let refusedTimer: ReturnType<typeof setTimeout> | undefined;
function libraryNewest(gen: number) { if (gen < libraryShown) return false; libraryShown = gen; return true; }
// The Undo stack's count as the backend's answers carry it: a delete's, a Hide's and an Undo's own answer, and
// /library/undo-depth for another page's changes. An answer older than the newest heard (its `version`) changes nothing.
let undoVersion = 0;
function undoOf(u: UndoDepth | null | undefined): Partial<State> {
  if (!u || u.version < undoVersion) return {};
  undoVersion = u.version;
  return { undoDepth: u.depth };
}
// The library without the cards a removal took, from its answer: no wait for the read that follows it. The answer counts as the
// newest library shown, or a read asked before the delete would bring the cards back until that one lands. An answer whose
// `undo` isn't the newest heard may be older than the Undo that brought them back: only the read knows, so nothing leaves.
// Call it after undoOf. Guard: probe-hidden undo:cards
function cardsOff(get: () => State, off: (i: LibraryItem) => boolean, u: UndoDepth | null | undefined): Partial<State> {
  const now = get().libraryItems, left = now.filter((i) => !off(i));
  if (!u || u.version !== undoVersion || left.length === now.length) return {};
  now.forEach((item, at) => { if (off(item)) takenOff.set(item.videoPath, { item, at }); });
  libraryShown = ++libraryGen;
  return { libraryItems: left };
}
// The items cardsOff took and where they were, for their Undo's answer (its `paths`): without them the playlist bar, which has
// its paths back at once, would show empty tiles until the library read lands, for good if that fails. One this page didn't
// take off itself (a reload since, another window's delete) comes with the read. Guard: probe-hidden undo:readFails
const takenOff = new Map<string, { item: LibraryItem; at: number }>();
function cardsBack(get: () => State, paths: string[], u: UndoDepth | null | undefined): Partial<State> {
  if (!u || u.version !== undoVersion) return {};
  const items = [...get().libraryItems], have = new Set(items.map((i) => i.videoPath));
  const back = paths.filter((p) => !have.has(p)).flatMap((p) => takenOff.get(p) ?? []).sort((a, b) => a.at - b.at);
  for (const p of paths) takenOff.delete(p);
  if (!back.length) return {};
  for (const { item, at } of back) items.splice(at, 0, item);
  libraryShown = ++libraryGen;
  return { libraryItems: items };
}
// The library read after a removal or its Undo, whose own words are in the status line already: nothing waits for it, and one
// that fails says so in the error modal, never in the status line, where it would take the place of what did happen. Not
// when something newer shows. Guard: probe-hidden undo:readFails, unsub:readFails
function rereadLibrary(get: () => State) {
  const read = get().loadLibrary(), gen = libraryGen;
  read.catch((e: unknown) => { if (gen > libraryShown) get().setError(libraryFailedWords(e)); });
}
// grows with every readBackend pass: one a fresh pass (Retry) replaced applies nothing when it answers at last
let passGen = 0;
// Browse's first load has gone out: once a page (init), by the pass that read what it needs, else after init's last pass
let browseLoaded = false;
// The first load asked outside a pass. It counts only with the sources there: without them nothing was asked, and the next
// pass that reads them loads it; a pass after one that counted leaves the grid as it is. Guard: probe-intro browse:refused:*
function loadBrowse(get: () => State) { browseLoaded = get().sources.length > 0; return get().reload(); }
const BACKEND_DOWN_WORDS = "Liascape's backend isn't answering, so your library can't be shown.";
// why a request failed: the backend's own words when it gave some (api/client.ts apiError), else its status
function whyFailed(e: unknown, notJson = "its answer made no sense") {
  const why = e instanceof TypeError || (e instanceof DOMException && e.name === "TimeoutError") ? "Liascape's backend isn't answering" : !(e instanceof ApiError) ? notJson : e.message.startsWith("/") ? `the backend answered ${e.status}` : e.message;
  return why.replace(/\.$/, "");
}
function libraryFailedWords(e: unknown) { return `Couldn't read your library: ${whyFailed(e, "its answer wasn't a library")}.`; }

// One read of everything the store mirrors (resync). A read fails → null → that piece stays as shown. Only the core
// reads decide "unreachable" (a fetch TypeError — no answer, or cross-origin dev: an answer without CORS headers): a
// side read that keeps failing (playlist names, undo depth, Steam status) must not keep init retrying forever.
type Setter = (p: Partial<State>) => void;
// The screens a carousel lists: the connected ones in use, in the backend's (arrangement) order
export const usedScreens = (v: ScreensView | null) => v?.screens.filter((x) => x.connected && x.use) ?? [];
// The screens that show a wallpaper: those, or with none of them connected the first connected one, whose "Don't use this
// screen" waits until one is back (the backend's rule: LiascapePlayerScreens.UsedNow). Guard: probe-screens screens:pop:onlyUnused
export const shownScreens = (v: ScreensView | null) => {
  const used = usedScreens(v);
  return used.length ? used : v?.screens.filter((x) => x.connected).slice(0, 1) ?? [];
};
// The target whose wallpaper a selection shows: a screen following All shows All's
export function effectiveTarget(v: ScreensView | null, id: string): string {
  if (id === "all") return "all";
  const x = v?.screens.find((s) => s.id === id);
  return x && !x.follows ? id : "all";
}
// Why no scene may play where a Library click would put it, else null: a screen with scenes off, and on All any one in use
// (a click there brings every screen back to All). The backend refuses the same (Web/ScreenOps.cs PlayRefusal), in these words
export function scenesOff(st: Pick<State, "screens" | "selected">): string | null {
  const x = shownScreens(st.screens).find((s) => !s.allowScenes && (st.selected === "all" || s.id === st.selected));
  return x ? `${x.name} doesn't allow scenes` : null;
}
// (All's wallpaper is none while every screen in use has its own: `all` then still holds what the last follower left showing)
const playingBy = (v: ScreensView | null, by: Record<string, string | null>, target: string) => {
  const used = usedScreens(v);
  return target === "all" && used.length && !used.some((x) => x.follows) ? null : by[target] ?? null;
};
// something plays on a screen, selected or not: what Stop stops. Guard: probe-screens screens:status:perScreen
export const anyPlaying = (s: State) => !!s.playingPath || usedScreens(s.screens).some((x) => !!playingBy(s.screens, s.playingBy, effectiveTarget(s.screens, x.id)));
// what plays where the shown bar plays: the ring on its item, its "Go to playing" and its travel to it
export const barPlaying = (s: State) => playingBy(s.screens, s.playingBy, s.barOf);
// The selection for what the user picked: that screen while it is connected and in use, else All. One screen left has no
// carousel to turn, so there it is what that screen shows: its own wallpaper, or All while it follows All (what a user with
// one screen always has). Guard: probe-screens screens:car:singleOwn, screens:car:unplugged
function selectionOf(v: ScreensView | null, picked: string): string {
  const used = usedScreens(v);
  if (used.length === 1) return effectiveTarget(v, used[0].id);
  return used.some((x) => x.id === picked) ? picked : "all";
}
// the selection, what plays per target and what plays on the selection, together: none is ever set without the others
function playingPatch(st: Pick<State, "screens" | "picked">, by: Record<string, string | null>): Pick<State, "selected" | "playingBy" | "playingPath"> {
  const selected = selectionOf(st.screens, st.picked);
  return { selected, playingBy: by, playingPath: playingBy(st.screens, by, effectiveTarget(st.screens, selected)) };
}
// API: whether toggle-loop-current holds what plays on a target: All's rotation and each screen's own hold on their own. Only
// the screens' view says so (/screens, WS screens-changed: whatever set or ended it); the WS toggle-loop-current is its words.
// Guard: probe-screens screens:status:loopOwn, screens:status:loopAll, screens:status:loopEnds; matrix cli:loopEnds
const loopsOn = (v: ScreensView | null, target: string) => !!v && (target === "all" ? v.allLooping : v.screens.some((x) => x.id === target && x.looping));
export const keptShown = (s: Pick<State, "screens" | "selected">) => loopsOn(s.screens, effectiveTarget(s.screens, s.selected));
// API: /current's `all` (= `path`) and `screens` (each screen with its own wallpaper)
const byTarget = (cur: { path: string | null; all?: string | null; screens?: Record<string, string | null> } | null | undefined): Record<string, string | null> =>
  ({ ...(cur?.screens ?? {}), all: cur?.all !== undefined ? cur.all : cur?.path ?? null });

// what the user picked: the page's own, before its first read of the screens the one kept in screens.json.
// Guard: probe-screens screens:car:picked
const pickedIn = (v: ScreensView, picked: string) => (pickedRead ? picked : v.picked || "all");

async function readBackend(set: Setter, get: () => State): Promise<boolean> {
  let unreachable = false;
  let heard = () => {};
  const alive = new Promise<void>((ok) => { heard = ok; }); // a read of this pass answered, whatever it said: the backend is up
  const r = <T,>(p: Promise<T>, core = true) => p.then((v) => { heard(); return { v }; }, (e) => {
    if (!(e instanceof TypeError)) heard(); else if (core) unreachable = true;
    return null;
  });
  const gen = ++passGen, libGen = ++libraryGen;
  // a live backend refused the library: say so at once, not after every read of the pass (another may hang; no backend at
  // all is init's to retry, until BACKEND_DOWN_MS). Guard: probe-intro intro:sideFail
  const libRead = api.library().then((v) => { libraryAnswer = v; return v; }, (e: unknown) => {
    if (gen === passGen && !get().libraryRead && !(e instanceof TypeError)) set({ libraryError: libraryFailedWords(e) });
    throw e;
  });
  const curQ = askCurrent(), applyHidden = askHidden(), screensQ = askScreens(), tGen = todoEvents;
  let hiddenDown = false, hiddenDamaged: string | null = null;
  const hiddenRead = api.hidden().catch((e: unknown) => { hiddenDown = e instanceof TypeError; hiddenDamaged = damagedOf(e); throw e; });
  // the bar of the screen that will be selected (the first read brings the selection kept in screens.json): one read, and no
  // moment of All's list before it
  const screensRead = screensQ.reply;
  const barRead = screensRead.then((v) => effectiveTarget(v, selectionOf(v, pickedIn(v, get().picked))), () => get().barTarget()).then((of) => bars.ask(of));
  // Each answer is applied as it lands, never after a slower one that has nothing to do with it (Steam's status on a slow line
  // kept the whole library back). A pass that a fresh one (Retry) replaced applies nothing, late answers included.
  const land = (apply: () => void) => {
    if (gen !== passGen) return;
    const st = get(), playingLine = st.status === "" || st.status === buildPlayingStatus(get); // no transient notice showing
    apply();
    if (playingLine) get().refreshPlayingStatus(); // the now-playing line follows (a transient notice reverts to it itself)
  };
  // settings and themes come in either order: the theme once both are known
  const theme = () => {
    const { themes: tl, settings: ss } = get();
    if (!tl.length || !ss) return;
    const name = (ss.theme as string) || tl[0]?.name, t = tl.find((x) => x.name === name) ?? tl[0];
    applyThemeVars(t); set({ theme: t });
  };
  const settings = r(api.settings()).then((v) => { land(() => { if (v && !settingsSavePending) { set({ settings: v.v }); theme(); } }); return v; });
  const themes = r(api.themes()).then((v) => land(() => { if (v) { set({ themes: v.v }); theme(); } }));
  // A backend that isn't up says nothing about the hidden cards: the gate stays shut without a word and init asks again (a
  // core read). One that is up and hasn't told them for BACKEND_DOWN_MS since it was first heard in a pass has failed to,
  // though later passes asked again: the cards never stay away for good. Guard: probe-intro intro:dead, intro:hiddenFail
  const hidden = r(hiddenRead).then((v) => land(() => {
    if (v) applyHidden(v.v);
    else if (!hiddenDown && get().hiddenGate === "wait") set({ hiddenGate: "failed" });
    if (!v) set({ hiddenDamaged });
  }));
  const hiddenBound = alive.then(() => new Promise<void>((ok) => setTimeout(() => {
    if (get().hiddenGate === "wait") set({ hiddenGate: "failed" });
    ok();
  }, BACKEND_DOWN_MS)));
  // …in, failed, or given up on: what the rest of the pass waits for
  const hiddenDone = Promise.race([hidden, hiddenBound]);
  // The cards, in one update (Intro.tsx turns the logo into the cards this one builds): the library, once the reads that
  // would change the cards right after are in or have failed too. The hidden ones would show and leave again; the theme and
  // the settings (motion, glow, scenes) would repaint them. What a card only wears (the playing ring, why a scene can't play)
  // doesn't hold it back. One of these that hangs holds the cards until init's bound or, /hidden, the pass's own, which then
  // shows the library without it; without /hidden's answer the grids say that and show no card (hiddenGate).
  // Guard: probe-intro intro:sideHang, intro:steamLate, intro:hiddenLate, intro:hiddenHang, intro:hiddenFail
  const cards = Promise.all([r(libRead), hiddenDone, settings, themes]).then(([lib]) => land(() => {
    if (lib) set({ ...(libraryNewest(libGen) ? { libraryItems: keepSame(get().libraryItems, itemsEdited.over(lib.v, libGen)) } : {}), libraryRead: true, libraryError: null });
  }));
  // what plays: the screens, the selection, its bar and its ring, together (playingPatch), after the cards, whose titles the
  // line names
  const playing = Promise.all([r(curQ.reply), r(screensRead, false), r(barRead), cards]).then(([cur, screens, bar]) => land(() => {
    const by = cur && curQ.fresh() ? byTarget(cur.v) : null;
    if (cur) set({ scenesBlocked: cur.v?.scenesBlocked ?? null, ...(by ? { playingBy: by } : {}), ...(curQ.holdFresh() ? { vramHold: cur.v?.vramHold ?? null } : {}) });
    // the screens only when their read succeeded; the ring of every selection from /current.screens, not only from events.
    // Guard: probe-screens screens:ring:reload
    if (screens && screensQ.take()) get().setScreens(screens.v, { playing: curQ.fresh() });
    else if (by) set(playingPatch(get(), by));
    // the bar only while it is still the selection's and unedited since; another one picked meanwhile is read by itself
    if (bar) bars.bring(bar.v);
    void bars.follow(); // (the same bar wanted, but an earlier read of it failed)
  }));
  playingRead = playing;
  const sourcesRead = r(api.sources());
  const sources = Promise.all([sourcesRead, settings]).then(([v, ss]) => land(() => {
    if (!v) return;
    const st = get(), p: Partial<State> = { sources: v.v };
    // a fresh install ticks only the source Browse showed first before the merge (the first shown): its first Browse
    // scrapes one site, not all of them; which are shown is in the settings. Guard: probe-firstrun src:fresh
    if (!st.sources.length && LS.get<string[] | null>("browseOn", null) == null) {
      const shown = shownSources({ sources: v.v, settings: (ss && !settingsSavePending ? ss.v : null) ?? st.settings });
      p.browseOn = shown.length ? [shown[0].name] : [];
      LS.set("browseOn", p.browseOn);
    }
    set(p);
  }));
  const side = <T,>(p: Promise<T>, apply: (v: T) => void) => r(p, false).then((v) => land(() => { if (v) apply(v.v); }));
  const steam = side(api.steamStatus(), (v) => { set({ steam: v }); coolFromRead(v); });
  // Browse's first load, once what it asks for and leaves out is known: the sources, their ticks and the settings, and the
  // hidden cards. Two saved filters show a set of the page's own instead of asking (localSetOn), so they wait for what
  // decides it: Favourites ✓ for Steam's sign-in, In my library ✓ for the library. A cooldown not known yet changes nothing:
  // the load asks during a known one too, and the backend's refusal, sent without asking Steam, starts it here (onLine).
  // Guard: probe-intro browse:steamLate, browse:favLate, browse:hiddenHang
  const browse = Promise.all([sourcesRead, settings, sources, hiddenDone]).then(async ([src, ss]) => {
    if (!src || !ss) return; // init loads it after its last pass
    const f = get().browseFilter;
    if (get().isWorkshop() && !isLocalSet(setModesOf(f, false)) && isLocalSet(setModesOf(f, true))) await steam;
    if (get().localSetOn()) await cards;
    if (gen !== passGen || browseLoaded) return;
    browseLoaded = true;
    void get().reload();
  });
  await Promise.all([cards, playing, sources, steam, browse,
    side(api.playlistNames(), (v) => set({ playlistNames: v })),
    side(api.undoDepth(), (v) => set(undoOf(v))),
    side(api.steamTodo(), (v) => { if (tGen === todoEvents) set({ steamTodo: "finished" in v && v.finished ? null : v }); }),
    side(api.libraryOps(), (v) => set({ libraryOps: v })),
  ]);
  return !unreachable;
}

// The page's first reads run beside its socket's opening: an apply's announcement sent before the socket was up never reached
// the page, and its first /current may have come before the player started what was announced (a reload or a second window
// right after an apply). Once the socket is up, every later change arrives as an event; ask /current once more for the one
// before it. Guard: matrix load:afterApply:wsLate. The screens the same way, once the first pass's own, older read has shown
// (it shows with the cards) or failed: then this one is all the page has. Guard: probe-screens screens:status:readFails
async function rereadPlaying(set: Setter, get: () => State) {
  const screensQ = askScreens();
  screensQ.reply.then(async (v) => { await playingRead; if (screensQ.take()) get().setScreens(v, { playing: false }); }, () => {});
  const q = askCurrent();
  const cur = await q.reply.catch(() => null);
  if (!cur || !q.fresh()) return;
  const playingLine = get().status === "" || get().status === buildPlayingStatus(get);
  set({ ...playingPatch(get(), byTarget(cur)), scenesBlocked: cur.scenesBlocked ?? null, ...(q.holdFresh() ? { vramHold: cur.vramHold ?? null } : {}) });
  if (playingLine) get().refreshPlayingStatus();
}
