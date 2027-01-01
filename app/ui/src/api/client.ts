import type * as B from "./backend.gen";

// API: typed client for the C# serve backend. The Electron shell launches the window with
// ?api=<port> (read from ~/.config/liascape/serve.port); browser dev: append ?api=PORT.
const params = new URLSearchParams(location.search);
const port = params.get("api") || localStorage.getItem("liascape_api_port") || "";
if (port) localStorage.setItem("liascape_api_port", port);
export const API = port ? `http://127.0.0.1:${port}` : "";
// API: media (/img /media /clip /anim /still) comes from the backend's media listener, the API's port + 1: another origin, so
// slow thumbnail and video loads fill the browser's 6 connections to IT and never queue an API call behind them
// (.claude/rules/backend/api.md § Security; docs/decisions.md § "Serve media from a second listener"). A page whose API
// port is unknown keeps media on the API's own origin, which still serves them. Guard: matrix browse:mediaPool.
const apiPort = Number(port || location.port);
const MEDIA = Number.isInteger(apiPort) && apiPort > 0 && apiPort < 65535 ? `http://127.0.0.1:${apiPort + 1}` : API;

// API: the backend's token (.claude/rules/backend/api.md § Security — every request but the static UI and /health needs it).
// The shell (app/shell/main.js) opens the window with ?token=<~/.config/liascape/serve.token>; browser dev: append
// &token=… yourself. Kept in sessionStorage (a reload keeps it) and taken out of the address bar at once.
const TOKEN_KEY = "liascape_token";
const urlToken = params.get("token");
if (urlToken) {
  try { sessionStorage.setItem(TOKEN_KEY, urlToken); } catch { /* storage off: this page load still has it */ }
  params.delete("token");
  const q = params.toString();
  try { history.replaceState(history.state, "", `${location.pathname}${q ? `?${q}` : ""}${location.hash}`); } catch { /* file:// edge cases */ }
}
const TOKEN = urlToken || (() => { try { return sessionStorage.getItem(TOKEN_KEY) || ""; } catch { return ""; } })();
// fetch(): the header. An <img>/<video> src or the WebSocket can't send one → ?token= (GET only, the backend's rule)
export const authHeaders = (h: Record<string, string> = {}): Record<string, string> => (TOKEN ? { ...h, "X-Liascape-Token": TOKEN } : h);
export const withToken = (url: string) => (TOKEN ? `${url}${url.includes("?") ? "&" : "?"}token=${encodeURIComponent(TOKEN)}` : url);

// route remote thumbs/gifs through the proxy (UA + Referer + CORS); local files via /media
const img = (u: string, referer?: string) =>
  withToken(`${MEDIA}/img?u=${encodeURIComponent(u)}${referer ? `&r=${encodeURIComponent(referer)}` : ""}`);
// API: `fv` — a library item's filesVersion (LibraryService.FilesVersionOf: its files' size + write time). A file rewritten at
// the same path (Steam downloading it again, a Redownload) gets a new URL, so the window's image cache never keeps the old
// picture; the backend ignores it (its own caches key on the file's write time). Guard: --probe probe-sidebar.js lib:thumbFollows
const fvq = (fv?: string | null) => (fv ? `&fv=${encodeURIComponent(fv)}` : "");
export const media = (path: string, fv?: string | null) => withToken(`${MEDIA}/media?path=${encodeURIComponent(path)}${fvq(fv)}`);
// API: the preview clips of a local video (/clip, the backend's Web/ClipStore.cs): what a card plays unhovered ("Not hovered")
// (components/clipSource.ts). clipInfo names the clip to play now for a box of w × h device pixels at a quality (`v`, an
// immutable file), the quality it was made at (`q`) and whether a better one is being made (`pending`: ask again); clipFile is
// that clip's bytes.
export type ClipQuality = "low" | "mid" | "high";
export type ClipInfo = { v: string | null; full: boolean; pending: boolean; q?: ClipQuality | null };
// `exact`: a clip of exactly that quality, a short sample when the stored clip is another (Settings' card preview)
export async function clipInfo(path: string, w: number, h: number, q: ClipQuality, exact = false, fv?: string | null): Promise<ClipInfo> {
  const r = await fetch(withToken(`${MEDIA}/clip?path=${encodeURIComponent(path)}&w=${w}&h=${h}&q=${q}&info=1${exact ? "&exact=1" : ""}${fvq(fv)}`));
  if (!r.ok) throw new Error(`/clip → ${r.status}`);
  return r.json();
}
// API: each quality's fps cap and its disk cost per wallpaper (MB: the store's median full clip, else a typical one) — the
// backend's own table (/clip/qualities), for Settings' card preview caption
export type ClipQualityInfo = { name: ClipQuality; fps: number; mb: number; measured: boolean };
export type ClipQualities = { qualities: ClipQualityInfo[] };
// one cache Settings → Housekeeping can clear (AppOps.CacheCategories): what a clear would free now, and after one what it freed
export type CacheSize = { id: string; bytes: number; count: number };
export type CacheCleared = CacheSize & { freedBytes: number };
export const clipQualities = () => jget<ClipQualities>("/clip/qualities").then((r) => r.qualities);
export const clipFile = (path: string, v: string) => withToken(`${MEDIA}/clip?path=${encodeURIComponent(path)}&v=${encodeURIComponent(v)}`);
// API: the app went inactive with these clip boxes last seen off screen (the backend shrinks a clip 2x wider than needed),
// or came back (idle false)
export const clipShrink = (idle: boolean, items: { path: string; w: number; h: number; q: ClipQuality }[]) =>
  fetch(`${API}/clip/shrink`, { method: "POST", headers: authHeaders({ "Content-Type": "application/json", "X-Liascape-Client": CLIENT_ID }),
    body: JSON.stringify({ idle, items } satisfies B.ServerHostClipShrinkBody) }).catch(() => undefined);
// API: POST /previews/seen — the previews made ahead of their cards (the backend's Web/PreviewBackfill.cs) go in this order:
// `side` (the sidebar's item), the `visible` cards, then `order` (the Library's own; sent only when it changed). `box`: a
// card's box in device px, which sizes the clips made for cards off screen.
export type PreviewsSeen = { visible: string[]; side: string | null; order?: string[]; box?: { w: number; h: number } };
export const previewsSeen = (body: PreviewsSeen) =>
  fetch(`${API}/previews/seen`, { method: "POST", headers: authHeaders({ "Content-Type": "application/json", "X-Liascape-Client": CLIENT_ID }),
    body: JSON.stringify(body) }).then((r) => r.ok, () => false);
// API: POST /clip/sweep-hold — a held quality change waits (ClipStore.HoldSweep); the hold is a lease the caller renews
export const clipSweepHold = (hold: boolean) =>
  fetch(`${API}/clip/sweep-hold`, { method: "POST", headers: authHeaders({ "Content-Type": "application/json", "X-Liascape-Client": CLIENT_ID }),
    body: JSON.stringify({ hold } satisfies B.ServerHostClipHoldBody) }).catch(() => undefined);
// animated preview: serve remote gifs from a disk cache (/anim, range/length → loops cleanly, like
// local /media) instead of the live /img proxy which flashes black at the gif loop seam.
// gif (remote OR local) → /anim, which trims the leading fade-from-black + serves seekable so it loops
// without a black seam. Other local formats (animated webp) loop fine raw → /media.
export const anim = (u: string, fv?: string | null) =>
  /^https?:/i.test(u) || /\.gif$/i.test(u) ? withToken(`${MEDIA}/anim?u=${encodeURIComponent(u)}${fvq(fv)}`) : media(u, fv);
// static thumbnail for an animated preview: a non-black/white extracted frame (so a gif not playing
// doesn't show the gif's black frame-0, AND so a gif used as a static thumbnail doesn't self-animate).
// Remote URLs and local gif/webp → /still (ffmpeg extract); plain local images → /media as-is.
// w = decode-to-size width. A SIZED request (card layer) always routes through /still so even big
// plain jpgs (WE previews are ~1024–1388px) decode down to the card's px → far less texture memory.
// A NATIVE request (enlarged modal, no w) only needs /still for gif/webp/remote (frame extraction);
// plain local images pass straight to /media uncropped + un-re-encoded (crisp, no quality loss).
export const still = (u: string, w?: number, fv?: string | null) => {
  if (w) return withToken(`${MEDIA}/still?u=${encodeURIComponent(u)}&w=${w}${fvq(fv)}`);
  return /^https?:/i.test(u) || /\.(gif|webp)$/i.test(u) ? withToken(`${MEDIA}/still?u=${encodeURIComponent(u)}${fvq(fv)}`) : media(u, fv);
};
// card thumbnails decode to this width (never upscales — min(w,iw) caps at the source). Generous
// enough for Large cards at hidpi; previews are usually ≤640px so most are served at native size.
export const CARD_STILL_W = 640;
// pick the right transport by URL shape: WE-local sources hand us absolute file paths (→ /media),
// everything else is a remote URL (→ /img proxy). Avoids blank WE-local thumbnails.
export const thumb = (u: string, referer?: string) =>
  /^https?:/i.test(u) ? img(u, referer) : media(u);
// A Browse card's still picture (components/Card.tsx), also the sidebar's Presets row fan (WorkshopSocial.tsx PresetFan): one
// address, so a picture the row loaded is the card's, from the browser's cache. A remote animated preview's still frame at
// the card's width (a gif's frame 0 is often black), else the item's own thumbnail; null = the item has no picture.
export const cardStill = (w: Pick<Wallpaper, "thumbnailUrl" | "animatedThumbnailUrl">): string | null =>
  w.animatedThumbnailUrl && /^https?:/i.test(w.animatedThumbnailUrl) ? still(w.animatedThumbnailUrl, CARD_STILL_W)
    : w.thumbnailUrl ? thumb(w.thumbnailUrl) : null;

// API: this page's id on every POST (X-Liascape-Client) — a state broadcast names the client that made the change, so a
// page ignores the echo of its own save (a resync over a pending playlistBar edit) and follows everyone else's
export const CLIENT_ID = globalThis.crypto?.randomUUID?.() ?? Math.random().toString(36).slice(2);

const ofScreen = (screen: string) => (screen === "all" ? "" : `?screen=${encodeURIComponent(screen)}`);
async function jget<T>(path: string, signal?: AbortSignal): Promise<T> {
  const r = await fetch(`${API}${path}`, { headers: authHeaders(), signal });
  if (!r.ok) throw await apiError(path, r);
  return r.json();
}
// API: a refused request's {error} words, its status, and `signIn` — the action needs the Steam sign-in (the UI's "Sign in to …")
export class ApiError extends Error {
  readonly status: number; readonly signIn: boolean;
  // API: a 429 Steam's cooldown answered (Helpers/SteamGate.cs SteamCooldownException.Body): how long it has left, in ms
  readonly cooldownMs: number | null;
  constructor(message: string, status: number, signIn = false, cooldownMs: number | null = null) {
    super(message); this.status = status; this.signIn = signIn; this.cooldownMs = cooldownMs;
  }
}
async function apiError(path: string, r: Response): Promise<ApiError> {
  let body: B.ErrorAnswer | null = null;
  if (r.headers.get("content-type")?.includes("json")) { try { body = await r.json(); } catch { /* not JSON after all */ } }
  return new ApiError(body?.error ?? `${path} → ${r.status}`, r.status, body?.signIn === true,
    r.status === 429 && typeof body?.cooldownMs === "number" ? body.cooldownMs : null);
}
// WS steam-todo / GET /steam-todo (Web/SteamTodo.cs): the current entry + the count, or `finished` (idle). `delivered` = Steam
// already has the current one (its download finished) — still the user's Next; `message` = the Steam app couldn't be opened /
// reached; `busy` = "Let the Steam app do all N" is asking Steam.
// POST /workshop/state: a Workshop item's subscription as the Browse sidebar shows it (disk + the unsubscribe queue + the to-do)
// GET /workshop/one-off: how "Download without subscribing" would get an item in the chosen download mode (the Steam client,
// the sign-in's subscribe-copy-unsubscribe), or null + why not (WorkshopDownloader.OneOffRouteOf)
export type OneOffRoute = { route: "steamapp" | "subscribe" | null; missing: string | null };
export type WorkshopSubState = { subscribed: boolean; pending: "subscribe" | "unsubscribe" | null; inLibrary: boolean; onDisk: boolean };
export const steamPageUrl = (workshopId: string) => `https://steamcommunity.com/sharedfiles/filedetails/?id=${workshopId}`;
// a Workshop item known only by its id and title (a preset's base): a Browse card to show or download it, Steam's page its key
export const workshopStub = (workshopId: string, title: string, isScene: boolean): Wallpaper => ({
  title, thumbnailUrl: "", animatedThumbnailUrl: null, pageUrl: steamPageUrl(workshopId), resolution: null, isScene, workshopId,
  addedAt: null, description: null, authorName: null, fileSizeBytes: null, subscriptions: null, favorites: null, tags: null,
});
export type SteamTodo =
  | { finished: true }
  | { finished?: false; action: "subscribe" | "unsubscribe"; index: number; total: number; remaining: number;
      current: { id: string; title: string }; delivered?: boolean; message?: string | null; busy?: boolean;
      // the current subscribe entry moves on by itself once Steam's files for it appear (they weren't there when its page opened)
      autoNext?: boolean };

let steamWarmedAt = 0;
async function jpost<T = void>(path: string, body?: unknown, signal?: AbortSignal): Promise<T> {
  const r = await fetch(`${API}${path}`, {
    method: "POST",
    headers: authHeaders({ "Content-Type": "application/json", "X-Liascape-Client": CLIENT_ID }),
    body: body === undefined ? undefined : JSON.stringify(body),
    signal,
  });
  // an error the backend explains ({error}: e.g. Steam's cooldown — "try again in N min") is shown as its own words
  if (!r.ok) throw await apiError(path, r);
  return (r.headers.get("content-type")?.includes("json") ? r.json() : undefined) as Promise<T>;
}

// ---- types (mirror the C# camelCase DTOs) ----
// API: GET / POST /settings: the backend's AppSettings by name, so a key it doesn't have fails the compile. The values are
// unknown: whoever reads one says its type
export type SettingKey = keyof B.AppSettings;
export type SavedSettings = { [K in SettingKey]?: unknown };
export interface FeatureHealth { id: string; label: string; ok: boolean | null; reason: string | null; affects: string[]; inUse?: boolean }
// API: GET /autostart (Helpers/Autostart.cs Status). state: runs | compositor (its config already runs restore: configFile) |
// wontRun (put `line` in the compositor's config) | unknown. entry: none | ours | foreign. missing: why no command resolves.
export interface AutostartStatus {
  enabled: boolean; state: "runs" | "compositor" | "wontRun" | "unknown"; reason: string; via: string | null;
  compositor: string | null; line: string; configFile: string | null; entry: "none" | "ours" | "foreign"; entryPath: string;
  exec: string | null; missing: string | null; error: string | null;
}

// API: POST /browse `filter` (Workshop only). `include` / `exclude` are Steam tag names (age rating, type, resolution, genre,
// feature — one flat set each; a tag is in at most one of them). The backend owns the semantics: within a group any included
// tag matches (Genre / Features: per genreMatch / featureMatch), across groups all must; an excluded tag hides; any age filter hides items
// without an age rating (WorkshopFilterColumn.tsx).
export interface WorkshopFilter {
  sort: string; trendDays: number; include: string[]; exclude: string[];
  // the included features: every one must match ("all", the default) or any of them ("any"); the same for genres, whose
  // default is "any" (docs/decisions.md § "AND Workshop features, OR genres, each switchable") — only these two groups have the choice
  featureMatch: "all" | "any"; genreMatch: "all" | "any";
}
// API: POST /browse `list` (Models/WorkshopList.cs): which Workshop items Browse shows — the whole Workshop (null), one
// creator's items, or the presets made for one scene (`name` / `avatar` only for the filter column's field; `scene`, the scene's own Browse
// result when the list was opened from it, only for its presets' "Uses" row: the backend gets the kind and id alone). A list
// sorts by "lastupdated" or "toprated" only and has no search (Steam's client protocol can't search a user's files or an
// item's children). The signed-in account's favourites are no list: GET /workshop/my-favorites, a filter row's set.
export type WsList = { kind: "creator"; id: string; name: string | null; avatar: string | null }
  | { kind: "presets"; id: string; name: string | null; scene?: Wallpaper | null } | null;
export type WsListSort = "lastupdated" | "toprated";
// API: the Browse sidebar's Workshop community pieces (Web/WorkshopSocialOps.cs). A comment's text is plain text — the backend
// takes it out of Steam's HTML — and is only ever rendered as text.
export type WsCreator = { steamId: string; name: string | null; avatar: string | null };
export type WsComment = { id: string; author: string; authorId: string | null; avatar: string | null; time: number; text: string };
type WsComments = { signedIn: boolean; owner: string; total: number; start: number; comments: WsComment[] };
export type WsCounts = { subscriptions: number; favorites: number };
export interface Source {
  index: number; name: string; supportsSearch: boolean; supportsPagination: boolean;
  supportsSorting: boolean; supportsTagFilter: boolean; pageSizeHint: number; available: boolean;
  // API: Settings' switch for it (AppSettings.SourcesOn, by name) when none is saved, and whether its own condition holds
  // (IBrowseSource.ReadyWith: the WE folder only while its auto-import is off). `available` is both with the switch saved
  // then; the store decides from its own settings instead (store `sourceShown`), so a flip shows at once.
  onByDefault: boolean; ready: boolean;
  // API: the UI filters this source's list itself from its items' tags / age rating (the local Wallpaper Engine folder)
  supportsLocalFilter?: boolean;
  // API: it lists a popular order of its own (IBrowseSource.SupportsPopular: the Workshop's trend, Wallhaven's toplist)
  supportsPopular?: boolean;
}
// API: Helpers/LibraryTrash.cs: a deleted wallpaper in the library's trash, named by `batch`, `source` and `key`. `blocked`: why
// it can't come back now, in the backend's words (null = it can); `note`: what coming back means when its files aren't here;
// `link`: only a link to files elsewhere, so `diskBytes` is 0
export type TrashId = { batch: string; source: string; key: string };
export type TrashItem = TrashId & { title: string; deletedAt: string; isScene: boolean; videoPath: string | null; thumbnailPath: string | null;
  animatedThumbnailPath: string | null; filesVersion: string | null; diskBytes: number; link: boolean; blocked: string | null; note: string | null };
// API: Helpers/TrashedPlaylists.cs: a deleted saved playlist in the trash, named by `batch`; `count`: its wallpapers; `blocked` as above
export type TrashPlaylist = { batch: string; name: string; count: number; deletedAt: string; blocked: string | null };
// API: GET /hidden (Helpers/HiddenItems.cs): what the user hid, per grid: the Library's by item path, Browse's by the card's page
// URL, with the source it was hidden on and the card itself (the Hidden filter row shows it again without asking the source)
export type HiddenScope = "library" | "browse";
export type HiddenEntry = { title: string | null; source?: string | null; card?: Wallpaper | null; hiddenAt?: string };
// how many steps Undo can take back; of two answers the one with the higher `version` is the newer (AppOps.UndoDepth)
export type UndoDepth = { depth: number; version: number };
export type HiddenState = { library: Record<string, HiddenEntry>; browse: Record<string, HiddenEntry> };
// API: GET /hidden and POST /hidden/start-over refused: `damaged` = the file doesn't parse, so starting over is a way on (any other
// failure, no answer among them, doesn't say so); `file`: where it is
export type HiddenUnreadAnswer = { error: string; damaged: boolean; file: string };
export class HiddenUnreadError extends ApiError {
  readonly damaged: string | null;
  constructor(message: string, status: number, damaged: string | null) { super(message, status); this.damaged = damaged; }
}
async function hiddenAnswer<T>(path: string, r: Response): Promise<T> {
  if (r.ok) return r.json();
  const why = (await r.clone().json().catch(() => null)) as Partial<HiddenUnreadAnswer> | null, e = await apiError(path, r);
  throw new HiddenUnreadError(e.message, e.status, why?.damaged === true && why.file ? why.file : null);
}
// API: POST /hidden/start-over: what is hidden now (nothing), and the name the damaged file is kept under (null: it could be read again)
export type HiddenStartedOver = HiddenState & { keptAs: string | null; undo: UndoDepth };
export type HideEntry = { key: string; title: string; source?: string; card?: Wallpaper };
export interface Wallpaper {
  title: string; thumbnailUrl: string; animatedThumbnailUrl: string | null; pageUrl: string;
  resolution: string | null; isScene: boolean; workshopId: string | null; addedAt: string | null;
  description: string | null; authorName: string | null; fileSizeBytes: number | null;
  // a Workshop result's creator (a Steam ID): its sidebar's creator row and comment thread
  authorId?: string | null;
  subscriptions: number | null; favorites: number | null; tags: string[] | null;
  // Workshop results: the item's YouTube trailer when known, and whether the backend looked it up (none ≠ not checked)
  youtubeUrl?: string | null; trailerKnown?: boolean;
  // the local Wallpaper Engine folder's items: project.json's age rating (a Workshop result's is in its tags)
  ageRating?: string | null;
  // API: the full file when the source's list names it (Wallhaven's): posted back with the result, /detail answers the
  // sidebar's look from it without asking the site
  fileUrl?: string | null;
  // API: a Workshop preset (also isScene: it plays its base scene) — listed only while presets can play (WorkshopTags.Build)
  isPreset?: boolean;
  // API: POST /workshop/details and GET /workshop/my-favorites (SteamWorkshopScraper.MapToResults): when Steam's item was made,
  // its vote score (0–1) and the items it requires (a preset: its base scene); null = unknown
  createdAt?: string | null; score?: number | null; children?: string[] | null;
  // the page's own: the index of the Browse source the card came from (store browseMerge.ts tags it as its page lands); the
  // backend ignores it when the card is posted back
  src?: number;
}
// API: one line of POST /browse/many (Web/BrowseOps.cs ManyAsync): a source's page, or why it has none (status 429 + cooldownMs:
// Steam's cooldown)
export type BrowseLine = { source: number; page: number; items?: Wallpaper[]; error?: string; status?: number; cooldownMs?: number };
// API: Browse's sort over every source (Models/BrowseSort.cs)
export type BrowseSort = { kind: "newest" | "popular"; days: number };
// API: GET /workshop/my-favorites (Web/WorkshopSocialOps.cs MyFavoritesAsync): the signed-in account's cached Workshop
// favourites that have details, in the list's order; `version` grows with every change, `loading` = the first load's progress
// (total null = not known yet), `error` = why the last load or check stopped. Signed out: signedIn false and nothing else.
export type FavoritesState = { signedIn: boolean; version: number; loading: { done: number; total: number | null } | null; error: string | null; items: Wallpaper[] };
interface Detail {
  title: string; previewUrl: string; downloadUrl: string;
  referrer: string | null; isScene: boolean; workshopId: string | null; isWorkshopAcquire: boolean;
  resolution: string | null; ageRating: string | null; youtubeUrl: string | null; pageUrl: string | null;
  authorName: string | null; description: string | null; fileSizeBytes: number | null;
  subscriptions: number | null; favorites: number | null; tags: string[] | null;
}
export interface LibraryItem {
  title: string; videoPath: string; thumbnailPath: string | null; animatedThumbnailPath: string | null;
  sourceId: string | null;
  isScene: boolean; workshopId: string | null; copiedSceneDir: string | null;
  hasCrashed: boolean; isWhitelisted: boolean; volumeOverride: number | null;
  speedOverride: number | null; addedAt: string;
  // API: set per screen: what it has on a place ("all" = the screens following All, or a screen's id) instead of the two above
  // (`props`: scene properties too, read with sceneProps); null = the same on every screen (components/itemPlace.ts)
  screens?: Record<string, { volume: number | null; speed: number | null; props: boolean }> | null;
  resolution: string | null; ageRating: string | null; youtubeUrl: string | null; pageUrl: string | null;
  authorName: string | null; description: string | null; fileSizeBytes: number | null;
  subscriptions: number | null; favorites: number | null; tags: string[] | null;
  // API: its size on disk, measured in the background (Web/LibraryFactsOps.cs); null = not measured yet
  diskBytes?: number | null;
  // API: GET /library only (WorkshopSubOps.MarkSubscribed): a Workshop item Steam keeps subscribed; false for the
  // library's own copy ("Unsubscribe without deleting") and a copy Steam doesn't have; absent for a non-Workshop item
  subscribed?: boolean | null;
  // Steam's servers said there's no public item with its id (removed, private): nothing to subscribe to
  offWorkshop?: boolean;
  // API: the watched folder that brought it in (Web/FolderWatch.cs); null = not a watched folder's
  watchedFrom?: string | null;
  // a scene's loudness under liascape-player (its current audio configuration): the applied LUFS, estimated (the
  // offline estimate — not played in this configuration yet) or measured (loudnessSeconds of audible play), the
  // estimate's confidence and, when low, its first note. null for a video / nothing known.
  loudnessLufs?: number | null; loudnessEstimated?: boolean | null; loudnessSeconds?: number | null;
  loudnessConfidence?: string | null; loudnessNote?: string | null;
  // a scene's fonts this machine showed with another family at its last load under liascape-player (the player's
  // `scene.fonts`: Consolas shown with Cascadia Mono); null = every one installed, or never loaded there
  fontStandIns?: { font: string; shown: string }[] | null;
  // API: a Wallpaper Engine preset (Helpers/Presets.cs; also isScene: it plays its base scene): its base's Workshop id, the
  // base's library folder (null = the library has none), the base's title, and why it can't play now (null = it plays:
  // "Needs its base scene", "Its preset file names no base scene", "Its base is a(n) … wallpaper, not a scene", "Presets play
  // only in the Liascape player")
  isPreset?: boolean; baseWorkshopId?: string | null; basePath?: string | null; baseTitle?: string | null; presetReason?: string | null;
  // API: a Workshop item an interrupted Steam download left empty (LibraryService.DownloadIncomplete): it never plays, the card
  // says "Download incomplete", the sidebar offers Redownload (POST /library/redownload)
  downloadIncomplete?: boolean;
  // API: the stamp of its picture and media files (LibraryService.FilesVersionOf): its media URLs carry it (`fv`), so a file
  // rewritten in place shows its new picture; a library-item-changed brings the new one
  filesVersion?: string | null;
  // API: the stamp of its scene properties' own values (LibraryService.ScenePropsVersionOf), null without any
  scenePropsVersion?: string | null;
}
// a long background operation of the library (Web/LibraryOps.cs): `clips` = the preview clips' queue: following "Video
// preview quality" (phase low | mid | high) or the cards' own first clips (make), `facts` = Steam's tags (steam), trailer
// pages (trailers), frame sizes (sizes)
export interface LibraryOp { id: string; phase: string; done: number; total: number }
// API: POST /library/scan (Helpers/FolderScanner.cs): kind video | gif | image | scene; folder = a Wallpaper Engine item
// folder; dir = its folder under the scanned one ("" at its top); inLibrary = the library has it (the same source, or the
// same Workshop id); preset = a Wallpaper Engine preset (kind scene; its base scene comes with it from the scanned folders).
// roots = the paths scanned, folders = those that are folders, watched = those already watched.
export interface FoundItem { path: string; kind: "video" | "gif" | "image" | "scene"; title: string; folder: boolean;
  workshopId: string | null; inLibrary: boolean; dir: string; preset: boolean; baseWorkshopId: string | null;
  // in Steam's own Workshop folder: a subscription, never imported (the WE auto-import's; Helpers/FolderScanner.cs)
  subscription: boolean }
// skipped = the Lively Wallpaper packages it can't import, each with why (Helpers/LivelyPackage.cs)
export interface ImportScan { roots: string[]; folders: string[]; items: FoundItem[];
  skipped: { path: string; title: string; reason: string }[]; unreadable: string[]; unsupported: number; duplicates: number;
  truncated: boolean; scenesOff: boolean; autoImport: boolean; watched: string[]; copy: boolean }
// API: an import from this PC that didn't end in the library (Web/ImportFailures.cs): its path, its file's name, and why in
// plain words
export interface ImportFailure { path: string; name: string; reason: string }
// API: POST /library/link (Web/LinkImportOps.cs Resolved): kind workshop | site | direct; id = the item's source id (also
// the download-progress id); source = the Browse source's name (a direct file: its server's host); media = video | gif |
// image | scene | preset (null: an unknown site's file not looked at)
export interface LinkTarget { kind: "workshop" | "site" | "direct"; id: string; title: string; source: string;
  media: "video" | "gif" | "image" | "scene" | "preset" | null; inLibrary: boolean }
// AppSettings.WatchedFolders (backend-owned: POST /settings never changes it)
export interface WatchedFolder { path: string; copy: boolean; skip: string[] }
interface SceneLoudnessStatus { running: boolean; done: number; total: number; current: string | null; failed: { path: string; error: string }[] }
export interface PlaylistSettings {
  order: 0 | 1; overrideGlobalSettings: boolean; intervalSeconds: number;
  // the rotation: switchWhenVideoEnds off → intervalSeconds is a timer; on → it is the minimum play time and
  // maxPlaySeconds the maximum, and separateSceneTiming gives scenes + still images their own
  // switchScenesAfterSeconds (wall-clock seconds; the minimum and maximum 0 = off, the maximum 0 or at least the
  // minimum, scenes-after at least 1) — player-adapter.md § Rotation
  switchWhenVideoEnds: boolean; maxPlaySeconds: number; separateSceneTiming: boolean; switchScenesAfterSeconds: number;
  // "When the playlist starts again" (gated by overrideGlobalSettings; else the globalPlaylistStart setting) — plan § Playlist start
  playlistStart: "start_over" | "resume";
  // WE-style transitions (gated by overrideGlobalSettings; else the globalTransition* fallbacks).
  transitionEnabled: boolean; transitionEffectIds: string[];
  transitionDurationMs: number; transitionDurationMaxMs: number; transitionShuffle: boolean;
}
export interface TransitionUniform { name: string; type: string; default: number[] | null }
export interface TransitionEffect {
  id: string; name: string; category: string; defaultOn: boolean;
  uniforms: TransitionUniform[] | null;
}
// a scene's user property (SceneProperties.Describe): value/default in WE's encoding — bool, number,
// colour "r g b" (0–1), combo key, text
export interface SceneProp {
  name: string; type: string; label: string; order: number; condition: string | null; visible: boolean;
  editable: boolean; unsupported: string | null; default: unknown; value: unknown; overridden: boolean;
  min: number | null; max: number | null; step: number | null; fraction: boolean; precision: number | null;
  options: { label: string; value: string }[] | null;
  // a scenetexture (a picture slot): what its value shows — a file (a pick, a preset's own; `path` for the preview), a texture
  // of the scene's own (`kind` "scene", no file), or null (the slot's own texture); `accepts`: the types its picker offers
  file?: SceneFile | null; accepts?: string[] | null;
}
export interface SceneFile { path: string | null; name: string; kind: "picture" | "video" | "scene"; missing: boolean;
  // the file's stamp (LibraryService.FilesVersionOf): its preview's URL carries it, so a file replaced at the same path shows its new picture
  version?: string | null }
export interface ScenePropsResp { path: string; props: SceneProp[] }
interface CustomPlaylist { videoPaths: string[]; settings: PlaylistSettings; name: string | null; }
export interface Theme {
  name: string; bgBase: string; bgMantle: string; bgCrust: string;
  surface0: string; surface1: string; surface2: string; textColor: string; subtext: string;
  muted: string; accent: string; accentFg: string; accentHover: string;
  danger: string; dangerBg: string; success: string; warn: string;
}

// One screen as the backend shows it (`GET /screens`, WS `screens-changed`: src/backend/Player/LiascapePlayerScreens.cs).
// `follows`: it shows All's wallpaper; `use` false: "Don't use this screen"; `playing`: what it shows (null: nothing)
export type ScreenView = Required<B.ScreenView>;
// every screen (connected or not) in the carousel's order, the rules on All, and the selection the app last kept;
// `knowsFocus`: the compositor says which screen has the focus, so "Keybinds act on: The focused screen" can be offered
export type ScreensView = Required<Omit<B.ScreensView, "screens">> & { screens: ScreenView[] };

export const api = {
  sources: () => jget<Source[]>("/sources"),
  // API: every ticked source's page in one request, each line handed over as it lands (an NDJSON stream: one connection to
  // the API for them all, so a slow source never queues the page's other calls). Resolves when the stream ends; `signal`
  // drops it. Guard: scripts/test-browse-stream.sh
  async browseMany(body: { asks: { source: number; page: number }[]; query?: string; filter?: WorkshopFilter; list?: { kind: string; id?: string; sort: WsListSort }; sort: BrowseSort },
    onLine: (l: BrowseLine) => void, signal?: AbortSignal): Promise<void> {
    const r = await fetch(`${API}/browse/many`, {
      method: "POST", signal, body: JSON.stringify(body),
      headers: authHeaders({ "Content-Type": "application/json", "X-Liascape-Client": CLIENT_ID }),
    });
    if (!r.ok || !r.body) throw await apiError("/browse/many", r);
    const reader = r.body.pipeThrough(new TextDecoderStream()).getReader();
    let rest = "";
    for (;;) {
      const { value, done } = await reader.read();
      if (value) rest += value;
      let nl;
      while ((nl = rest.indexOf("\n")) >= 0) {
        const line = rest.slice(0, nl).trim(); rest = rest.slice(nl + 1);
        if (line) { try { onLine(JSON.parse(line) as BrowseLine); } catch { /* a torn line: its source stays on its way */ } }
      }
      if (done) return;
    }
  },
  detail: (source: number, result: Wallpaper) => jpost<Detail>("/detail", { source, result } satisfies B.ServerHostDetailReq),
  settings: () => jget<SavedSettings>("/settings"),
  saveSettings: (s: SavedSettings) => jpost("/settings", s),
  // API: /player-engine — whether liascape-player can run (+ why not), its scene and low-VRAM status
  playerStatus: () => jget<{ available: boolean; binary: string | null; reason: string | null;
    scenes?: { available: boolean; reason: string | null; assets_dir: string | null };
    vram?: { low_active: boolean | null; mode: string; total_mib?: number | null } | null }>("/player-engine"),
  // API: /health/features — features a missing build piece / tool breaks here (FeatureHealth.cs); `affects` = the
  // settings keys whose rows get a warning icon. ok null = not known yet.
  featureHealth: () => jget<{ features: FeatureHealth[] }>("/health/features"),
  // API: "Start with your desktop": what this session runs, the compositor line, the entry as it is (Helpers/Autostart.cs)
  autostart: () => jget<AutostartStatus>("/autostart"),
  // API: a folder's (or dropped files') wallpapers listed before anything lands (Web/FolderImportOps.cs Scan), then the ticked
  // ones imported in the background (`watch`: that folder from then on; `skip`: what was left unticked, which a watch never
  // imports and a preset never brings as its base; `roots`: the folders scanned, where a ticked preset's base is looked for)
  scanImport: (paths: string[]) => jpost<ImportScan>("/library/scan", { paths } satisfies B.FolderImportOpsScanReq),
  // API: an import from a link (Web/LinkImportOps.cs): what it names (400 {error} = why it can't be imported), then the
  // import — the item, {already} when the library has it, {skipped} from the Steam to-do, 400 {error} with why
  resolveLink: (url: string, signal?: AbortSignal) => jpost<LinkTarget>("/library/link", { url } satisfies B.ServerHostLinkReq, signal),
  importLink: (url: string, signal?: AbortSignal) => jpost<LibraryItem & { already?: boolean; skipped?: boolean; message?: string }>("/library/import-link", { url } satisfies B.ServerHostLinkReq, signal),
  importFound: (body: { paths: string[]; copy: boolean; watch?: string | null; skip?: string[]; roots?: string[] }) =>
    jpost<{ queued: number }>("/library/import-found", body),
  // API: the failed imports no page has shown yet (WS `import-failures` carries them too); `seen` = shown here, and closed
  importFailures: () => jget<{ failures: ImportFailure[] }>("/library/import-failures"),
  importFailuresSeen: (paths: string[]) => jpost<{ failures: ImportFailure[] }>("/library/import-failures/seen", { paths } satisfies B.ImportFailuresSeenReq),
  // API: a watched folder added, its link / copy choice changed, or no longer watched (settings-changed {watchedFolders})
  editWatched: (body: { path: string; copy?: boolean; remove?: boolean }) => jpost("/library/watched", body),
  libraryClear: () => jpost("/library/clear"),
  // API: the caches Settings → Housekeeping clears (ServerHost /cache/size, /cache/clear; ids and folders: AppOps.CacheCategories).
  // A clear names its ids (an unknown one → 400); each answer says what it freed and what the cache still holds.
  cacheSize: () => jget<{ categories: CacheSize[] }>("/cache/size"),
  clearCache: (ids: string[]) => jpost<{ categories: CacheCleared[]; freedBytes: number; count: number }>("/cache/clear", { ids } satisfies B.ServerHostCacheClearReq),
  themes: () => jget<Theme[]>("/themes"),
  library: () => jget<LibraryItem[]>("/library"),
  libraryDelete: (item: LibraryItem) => jpost("/library/delete", item),
  // `place` ("all" or a screen's id): on a wallpaper set per screen, there alone; absent = on every screen
  libraryVolume: (path: string, intValue: number | null, place?: string) => jpost("/library/volume", { path, intValue, place } satisfies B.ServerHostOverrideReq),
  librarySpeed: (path: string, doubleValue: number | null, place?: string) => jpost("/library/speed", { path, doubleValue, place } satisfies B.ServerHostOverrideReq),
  // API: the sidebar's "Set per screen" (on) / "Same everywhere": the values as they are then; `lost`: some went, Undo has them
  libraryPerScreen: (path: string, on: boolean) =>
    jpost<Pick<LibraryItem, "volumeOverride" | "speedOverride" | "screens"> & { lost: boolean; undo: UndoDepth }>("/library/per-screen", { path, on } satisfies B.ServerHostPerScreenReq),
  // live drag preview — set the playing wallpaper's volume/speed NOW, no persist (see /preview)
  // API: paths = the item(s) being edited; omitted = whatever is playing; global = the Settings page's
  // global sliders (every live wallpaper without its own override for that field — override ?? global); screen = the settings
  // popover's (what that screen alone shows, unless the wallpaper has its own value)
  preview: (body: { volume?: number; speed?: number; paths?: string[]; global?: boolean; screen?: string; place?: string }) => jpost("/preview", body),
  libraryWhitelist: (path: string, value: boolean) => jpost("/library/whitelist", { path, value } satisfies B.ServerHostWhitelistReq),
  // API: a crashed scene playable again (the backend broadcasts library-item-changed {hasCrashed: false})
  libraryClearCrash: (path: string) => jpost<{ cleared: boolean }>("/library/clear-crash", { path } satisfies B.ServerHostPathReq),
  // API: answers once the preset's base scene has come or failed, or the preset is gone; `page` = its download's id, whose card
  // says what it waits for meanwhile
  libraryPresetBase: (path: string, page: string, signal?: AbortSignal) =>
    jpost<B.ServerHostPresetBaseAnswer>("/library/preset-base", { path, page } satisfies B.ServerHostPresetBaseReq, signal),
  // API: every crash mark at once (Settings → Housekeeping; AppOps.ClearAllCrashes: library-item-changed per item, as above)
  libraryClearCrashAll: () => jpost<{ cleared: number }>("/library/clear-crash-all", {}),
  // API: Web/RedownloadOps.cs — the download mode's order: done = whole again; openedInSteam = its page waits in the Steam app
  libraryRedownload: (path: string, signal?: AbortSignal) => jpost<{ done: boolean; openedInSteam: boolean; message: string }>("/library/redownload", { path } satisfies B.ServerHostPathReq, signal),
  // API: a scene's user properties (project.json general.properties) — list, set (saved per item + live),
  // reset (name: one, none: all), and the drag twin (live, nothing saved)
  // `place`: as libraryVolume's
  sceneProps: (path: string, place?: string) => jget<ScenePropsResp>(`/library/scene-props?path=${encodeURIComponent(path)}${place ? `&place=${encodeURIComponent(place)}` : ""}`),
  setSceneProp: (path: string, name: string, value: unknown, place?: string) => jpost<ScenePropsResp>("/library/scene-props", { path, name, value, place } satisfies B.ServerHostScenePropReq),
  resetSceneProp: (path: string, name?: string, place?: string) => jpost<ScenePropsResp>("/library/scene-props", { path, name, reset: true, place } satisfies B.ServerHostScenePropReq),
  previewSceneProp: (path: string, name: string, value: unknown, place?: string) => jpost("/library/scene-props/preview", { path, name, value, place } satisfies B.ServerHostScenePropReq),
  librarySync: () => jpost<{ added: string[] }>("/library/sync"),
  // API: the offline scene loudness estimate (a background queue, one nice'd child at a time): queue every scene (or
  // `paths`) — `force` recalculates what's already estimated for its current configuration —, cancel, status
  sceneLoudnessEstimate: (force: boolean, paths?: string[]) => jpost<{ queued: number }>("/library/scene-loudness/estimate", { force, paths } satisfies B.ServerHostSceneLoudnessReq),
  sceneLoudnessCancel: () => jpost<{ cancelled: boolean }>("/library/scene-loudness/cancel"),
  sceneLoudnessStatus: () => jget<SceneLoudnessStatus>("/library/scene-loudness/status"),
  // API: `failed` = the items that stayed in the library (the trash could not take them: a full disk, a read-only folder)
  // `undo`: here and in every answer that changes the Undo stack, the stack after it (store `undoOf`)
  trash: (items: LibraryItem[]) => jpost<{ batch: string; failed?: { videoPath: string; title: string }[]; undo: UndoDepth }>("/library/trash", { items } satisfies B.ServerHostTrashReq),
  // API: ok false + `message` = too late (a Delete from source's unsubscribe is reaching Steam right now): nothing changed and
  // the batch stays, so Undo again once it's done brings it back and subscribes it again (AppOps.Undo)
  // `failed`: the items it couldn't put back; they are still in the trash and on the Undo stack. None came back → ok false
  // `kind` "hide": the Undo showed a Hide's cards again (nothing came back into the library); "playlist": a saved playlist's
  // delete undone, `title` the name it is back under (a free one when its own was saved again since)
  undo: () => jpost<{ ok: boolean; count: number; title: string | null; message?: string | null; kind?: "trash" | "hide" | "playlist" | "screens"; paths?: string[]; failed?: { videoPath: string; title: string; nameTaken?: boolean }[]; undo: UndoDepth }>("/library/undo"),
  undoDepth: () => jget<UndoDepth>("/library/undo-depth"),
  // API: the deleted wallpapers and saved playlists, each newest first; the picked ones back (AppOps.RestoreTrashed). `failed`: still in
  // the trash with the reason, but for `gone` ones, restored by another click or window already; `waits`: its files come once
  // Steam has downloaded it again
  trashed: () => jget<{ items: TrashItem[]; playlists: TrashPlaylist[] }>("/library/trash"),
  restoreTrashed: (items: TrashId[], playlists: string[]) => jpost<{ restored: (TrashId & { videoPath: string; title: string; waits: boolean })[];
    failed: (TrashId & { title: string; reason: string; gone: boolean })[];
    restoredPlaylists: { batch: string; name: string }[]; failedPlaylists: { batch: string; name: string; reason: string; gone: boolean }[];
    undo: UndoDepth }>("/library/trash/restore", { items, playlists } satisfies B.ServerHostTrashRestoreReq),
  // API: the cards hidden from a grid (Helpers/HiddenItems.cs): `hide` goes on the Undo stack, `unhide` doesn't; both answer
  // the whole state (WS `hidden-changed` carries it too)
  hidden: async (signal?: AbortSignal) => hiddenAnswer<HiddenState>("/hidden", await fetch(`${API}/hidden`, { headers: authHeaders(), signal })),
  startHiddenOver: async (signal?: AbortSignal) => hiddenAnswer<HiddenStartedOver>("/hidden/start-over",
    await fetch(`${API}/hidden/start-over`, { method: "POST", headers: authHeaders({ "X-Liascape-Client": CLIENT_ID }), signal })),
  hide: (scope: HiddenScope, hide: HideEntry[]) => jpost<HiddenState & { undo: UndoDepth }>("/hidden", { scope, hide } satisfies B.ServerHostHiddenReq),
  unhide: (scope: HiddenScope, keys: string[]) => jpost<HiddenState>("/hidden", { scope, unhide: keys } satisfies B.ServerHostHiddenReq),
  libraryOps: () => jget<{ ops: LibraryOp[] }>("/library/ops").then((r) => r.ops),
  // API: `oneOff` = a Workshop item's "Download without subscribing" (a one-off copy, never a subscription; the backend's
  // WorkshopDownloader.AcquireOneOffAsync)
  download: (source: number, result: Wallpaper, apply: boolean, screen: string, signal?: AbortSignal, oneOff = false) =>
    // `skipped`: the user skipped / stopped it in the Steam to-do — not a failure. `notApplied`: downloaded, but a preset
    // that still can't play (its base scene didn't come), or what `screen` ("all" or a screen's id) refuses: the reason,
    // nothing applied
    jpost<LibraryItem & { skipped?: boolean; message?: string; notApplied?: string }>("/download", { source, result, apply, screen, oneOff } satisfies B.ServerHostDownloadReq, signal),
  transitions: () => jget<TransitionEffect[]>("/transitions"),
  // cache-bust frag/vert: the GLSL is regenerated during dev, and a stale Electron HTTP-cache
  // entry would replay an old (possibly broken) shader. Tiny text, fetched once per picker open.
  transitionFragUrl: (id: string) => withToken(`${API}/transitions/frag/${encodeURIComponent(id)}?t=${Date.now()}`),
  transitionVertUrl: () => withToken(`${API}/transitions/vert?t=${Date.now()}`),
  transitionPreviewUrl: (which: "a" | "b") => withToken(`${API}/transitions/preview/${which}`),
  // API: a bar's list, settings and name: All's ("all"), or `?screen=<id>` a screen's own; a save keeps what it leaves out
  playlistState: (screen = "all") => jget<CustomPlaylist | null>(`/playlist/state${ofScreen(screen)}`),
  savePlaylistState: (p: Partial<CustomPlaylist>, screen = "all", signal?: AbortSignal) => jpost(`/playlist/state${ofScreen(screen)}`, p, signal),
  playlistNames: () => jget<string[]>("/playlist/names"),
  savePlaylist: (name: string, playlist: CustomPlaylist, screen: string) => jpost("/playlist/save", { name, playlist, screen } satisfies B.ServerHostSavePlaylistReq),
  loadPlaylist: (name: string) => jpost<CustomPlaylist | null>("/playlist/load", { name } satisfies B.ServerHostNameReq),
  // API: a saved playlist into the trash (one Undo step) / under another name (409 {error}: another playlist has it); both
  // answer the name it is (was) saved under. Every bar saved as it follows, each screen's own too (AppOps)
  deletePlaylist: (name: string) => jpost<{ name: string; undo: UndoDepth }>("/playlist/delete", { name } satisfies B.ServerHostNameReq),
  renamePlaylist: (name: string, newName: string) =>
    jpost<{ name: string }>("/playlist/rename", { name, newName } satisfies B.ServerHostRenamePlaylistReq),
  // API: `screen` = a screen's id (it gets the playlist as its own) or "all" (every screen follows All again), as for apply; `listOf` = whose
  // bar the list is (a follower's copy of All's takes its name)
  playPlaylist: (paths: string[], settings: PlaylistSettings, screen: string, listOf: string) =>
    jpost<{ message: string }>("/playlist/play", { paths, settings, screen, listOf } satisfies B.ServerHostPlayReq),
  playFrom: (paths: string[], startIndex: number, settings: PlaylistSettings, screen: string, listOf: string) =>
    jpost<{ message: string }>("/playlist/play-from", { paths, startIndex, settings, screen, listOf } satisfies B.ServerHostPlayFromReq),
  // API: `found` = Steam's own files on this PC (its steamclient.so, the Workshop folder the settings name): the Library's welcome
  // API: `cooldownMs` = how long Steam's cooldown has left (0 = none; Helpers/SteamGate.cs), stamped with when it was asked and
  // answered: the store counts from the answer and drops a read older than its last change (store coolFromRead)
  steamStatus: async () => {
    const cooldownAsked = Date.now();
    const r = await jget<{ signedIn: boolean; rejected?: boolean; accountName: string; daysLeft: number | null; mode: string; usable?: boolean;
      cooldownMs?: number; found?: { client: boolean; workshopFolder: boolean } }>("/steam/status");
    return { ...r, cooldownAsked, cooldownAt: Date.now() };
  },
  // API: the Workshop's Browse pages ride one anonymous Steam session the backend drops after a few idle minutes; this asks
  // it to connect ahead of a page the user is about to ask for (SteamAnonymous.Warm). Fire and forget: it never fails
  // visibly, and a hover sends it at most every 20 s. Guard: probe-steam browse:warm
  steamWarm: () => {
    if (Date.now() - steamWarmedAt < 20_000) return;
    steamWarmedAt = Date.now();
    jpost("/steam/warm").catch(() => {});
  },
  // API: the open window's heartbeat: "Use the Steam app" keeps its Steam connection while the beats come, plus a short tail
  // (Helpers/SteamClientHold.cs); it never connects by itself. `beatMs`: when to beat next. Guard: probe-steam browse:appPresence
  steamAppPresence: () => jpost<{ connected: boolean; beatMs: number }>("/steam/app-presence"),
  qrStart: () => jpost("/steam/qr/start"),
  qrCancel: () => jpost("/steam/qr/cancel"),
  signout: () => jpost("/steam/signout"),
  // API: the password sign-in (SteamOps). The password goes in this one request body and nowhere else; the code steps
  // come over WS (steam-login-code) and are answered by loginCode. A refused start / code → Error(backend's words).
  steamLogin: (username: string, password: string) => jpost("/steam/login", { username, password } satisfies B.ServerHostLoginReq),
  steamLoginCode: (code: string) => jpost("/steam/login/code", { code } satisfies B.ServerHostCodeReq),
  steamLoginCancel: () => jpost("/steam/login/cancel"),
  // API: the unsubscribe reaches Steam after `unsubscribeInMs` (the backend's Undo window, SteamOps.UnsubUndoWindow); an Undo
  // before then keeps the subscription untouched
  deleteFromSource: (items: LibraryItem[]) => jpost<{ batch: string; unsubscribeInMs?: number; failed?: { videoPath: string; title: string }[]; undo: UndoDepth }>("/workshop/delete-from-source", { items } satisfies B.ServerHostTrashReq),
  workshopQueue: () => jget<{ pending: string[]; hasPending: boolean }>("/workshop/queue"),
  // API: "Open on Steam" → the Steam CLIENT (steam://url/CommunityFilePage/<id>, its own route — /open is http(s) only);
  // ok:false = the Steam app couldn't be opened → the caller falls back to the https page (openOnSteam below)
  openSteamPage: (workshopId: string, watch?: "favorite") =>
    jpost<{ ok: boolean; watching: boolean }>("/steam/open-page", (watch ? { workshopId, watch } : { workshopId }) satisfies B.ServerHostOpenPageReq),
  // API: the Browse sidebar's subscription toggle (Web/WorkshopSubOps.cs) — state from disk + the queue + the to-do only
  workshopState: (ids: string[]) => jpost<Record<string, WorkshopSubState>>("/workshop/state", { ids } satisfies B.ServerHostIdsReq),
  // API: how "Download without subscribing" would get an item: the mode's own route, or none + why (in their words)
  workshopOneOff: () => jget<OneOffRoute>("/workshop/one-off"),
  workshopSubscribe: (workshopId: string, title: string) =>
    jpost<{ subscribed: boolean; inSteamTodo: boolean; message: string }>("/workshop/subscribe", { workshopId, title } satisfies B.ServerHostWorkshopIdReq),
  workshopUnsubscribe: (workshopId: string, title: string) =>
    jpost<{ inLibrary: boolean; batch: string | null; unsubscribeInMs?: number; failed?: { videoPath: string; title: string }[]; undo: UndoDepth }>("/workshop/unsubscribe", { workshopId, title } satisfies B.ServerHostWorkshopIdReq),
  // the Browse sidebar's creator, favourite and comments; favourite / post without a sign-in → ApiError.signIn
  workshopCreator: (id: string, owner?: string | null) =>
    jget<WsCreator>(`/workshop/creator?id=${encodeURIComponent(id)}${owner ? `&owner=${encodeURIComponent(owner)}` : ""}`),
  // API: the filter column's Author field (Helpers/SteamAuthors.cs): a Steam ID, a profile link or a name seen before → the
  // account; what it can't take → ApiError with the words for the field's error state (400 / 404), Steam's cooldown 429
  workshopAuthor: (q: string) => jget<WsCreator>(`/workshop/author?q=${encodeURIComponent(q)}`),
  workshopFavorite: (id: string) => jget<{ signedIn: boolean; favorited: boolean | null }>(`/workshop/favorite?id=${encodeURIComponent(id)}`),
  workshopSetFavorite: (workshopId: string, favorite: boolean) => jpost<{ favorited: boolean }>("/workshop/favorite", { workshopId, favorite } satisfies B.ServerHostFavoriteReq),
  workshopComments: (id: string, owner: string | null | undefined, start: number, count: number) =>
    jget<WsComments>(`/workshop/comments?id=${encodeURIComponent(id)}${owner ? `&owner=${encodeURIComponent(owner)}` : ""}&start=${start}&count=${count}`),
  workshopPostComment: (workshopId: string, owner: string | null | undefined, text: string, count: number) =>
    jpost<WsComments>("/workshop/comment", { workshopId, owner, text, count } satisfies B.ServerHostCommentReq),
  // API: the favourites cache: `open` (the set shows) starts the first load or the id diff, `check` the count check, both in
  // the background (the backend's own pace); `none` only reads. Signed out → {signedIn: false}, filled in here.
  workshopMyFavorites: (sync: "none" | "open" | "check") =>
    jget<Partial<FavoritesState>>(`/workshop/my-favorites?sync=${sync}`).then((r): FavoritesState =>
      ({ signedIn: !!r.signedIn, version: r.version ?? 0, loading: r.loading ?? null, error: r.error ?? null, items: r.items ?? [] })),
  // API: the shared details cache (Web/WorkshopSocialOps.cs DetailsBatchAsync): at most 2000 digit ids; the ones Steam has
  // no public, playable item for are left out
  workshopDetails: (ids: string[]) => jpost<{ items: Wallpaper[] }>("/workshop/details", { ids } satisfies B.ServerHostIdsReq),
  // API: Steam's current counts of one item (the Library sidebar; a Browse result carries its own)
  workshopCounts: (id: string) => jget<WsCounts>(`/workshop/counts?id=${encodeURIComponent(id)}`),
  // API: a preset's base (WorkshopSocialOps.BaseAsync): title / kind null when Steam has no such public item, libraryPath its
  // library folder (null = not in the library); 404 = not a preset
  workshopBase: (id: string) =>
    jget<{ baseId: string; title: string | null; kind: string | null; libraryPath: string | null }>(`/workshop/base?id=${encodeURIComponent(id)}`),
  // API: a scene's presets for the sidebar's Presets row (WorkshopSocialOps.PresetsOfAsync): how many name it (Steam's total,
  // under the filter its list takes) and the first three of its list in `sort`; presets off → total 0
  workshopPresets: (id: string, filter: WorkshopFilter, sort: WsListSort) =>
    jpost<{ total: number; items: Wallpaper[] }>("/workshop/presets", { id, filter, sort } satisfies B.ServerHostPresetsOfReq),
  // "Unsubscribe without deleting": its own route; the library copy is kept (kept = links turned into the library's own copy)
  workshopUnsubscribeKeep: (workshopId: string, title: string) =>
    jpost<{ inLibrary: boolean; kept: number }>("/workshop/unsubscribe-keep", { workshopId, title } satisfies B.ServerHostWorkshopIdReq),
  // API: the Steam to-do (the pages the user clicks in the Steam app, one at a time — .claude/rules/backend/sources-steam.md § Workshop downloads)
  steamTodo: () => jget<SteamTodo>("/steam-todo"),
  steamTodoAction: (a: "next" | "reopen" | "skip" | "stop" | "use-steam-app") => jpost<{ error?: string | null } | void>(`/steam-todo/${a}`),
  open: (body: { path?: string; url?: string; reveal?: boolean; isScene?: boolean; workshopId?: string | null; copiedSceneDir?: string | null }) => jpost("/open", body),
  // API: a library video / GIF in the desktop's default app for its type — 403 for anything else (.claude/rules/backend/api.md § Security)
  openMedia: (path: string) => jpost("/open/media", { path } satisfies B.ServerHostPathReq),
  duration: (path: string) => jget<{ seconds: number }>(`/library/duration?path=${encodeURIComponent(path)}`),
  // API: `screen` = a screen's id (it gets the wallpaper as its own) or "all" (every screen follows All again)
  apply: (path: string, screen = "all") => jpost("/apply", { path, screen } satisfies B.ServerHostApplyReq),
  stop: () => jpost("/stop"),
  // API: `screen` as for apply; none = the screens the keybind rule names
  next: (screen?: string) => jpost("/next", screen ? { screen } : {}),
  prev: (screen?: string) => jpost("/prev", screen ? { screen } : {}),
  random: (screen?: string) => jpost("/random", screen ? { screen } : {}),
  pause: () => jpost("/pause"),
  // API: `all` = what All plays (= `path`), `screens` = each screen with its own wallpaper → what it shows
  current: () => jget<{ path: string | null; all?: string | null; screens?: Record<string, string | null>; sceneId: string | null; playing: boolean; timed: boolean; position: number | null; keep?: boolean; keeps?: Record<string, boolean>; paused?: boolean; scenesBlocked?: string | null; vramHold?: string | null }>("/current"),
  // API: the screens Liascape has seen, in the carousel's order (Web/ScreenOps.cs); WS screens-changed sends it again
  screens: () => jget<ScreensView>("/screens"),
  // one screen's own fields (`follow: true`: back to All's wallpaper), and the rules on All
  patchScreen: (id: string, patch: Partial<Pick<ScreenView, "name" | "use" | "fit" | "fpsCap" | "sceneFps" | "volume" | "muted" | "speed" | "allowScenes" | "x" | "y"> & { follow: true }>) =>
    jpost(`/screens/${encodeURIComponent(id)}`, patch),
  patchScreensAll: (p: Partial<Pick<ScreensView, "keybinds" | "soundFrom" | "span" | "spanFit">>) => jpost("/screens/all", p),
  // the carousel's selection, kept across restarts (screens.json `picked`)
  pickScreen: (id: string) => jpost("/screens/picked", { id } satisfies B.ServerHostPickReq),
};
