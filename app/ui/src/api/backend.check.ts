// API: the UI's types for what the backend answers, checked at compile time against the backend's own shapes
// (backend.gen.ts, written from the C# types by `liascape-backend api-shapes`): every field the UI reads must be one the
// backend sends, of the same kind (string / number / boolean / array / object). A rename or a removed field on either side
// fails `npm run build` here, naming the field; request bodies are checked where client.ts sends them (`satisfies`, or
// `Sends` below for a body the caller builds). scripts/test-backend-api-shapes.sh keeps backend.gen.ts current.
import type * as B from "./backend.gen";
import type * as UI from "./client";
import type { LiascapeEvent } from "./events";

type Kind<X> = X extends undefined | null ? never : X extends string ? "string" : X extends number ? "number" : X extends boolean ? "boolean"
  : X extends readonly unknown[] ? "array" : X extends object ? "object" : "unknown";
// the UI's fields the backend never sends
type Unsent<T, S> = Exclude<keyof T, keyof S>;
// the fields both have whose kinds differ: a reply's (S) must fit the UI's (T), a request's the other way; `unknown` on either
// side fits anything
type Unfit<A, B> = unknown extends A ? false : unknown extends B ? false : [Kind<A>] extends [Kind<B>] ? false : true;
type Misread<T, S> = { [K in keyof T & keyof S]-?: Unfit<S[K], T[K]> extends true ? K : never }[keyof T & keyof S];
type Missent<T, S> = { [K in keyof T & keyof S]-?: Unfit<T[K], S[K]> extends true ? K : never }[keyof T & keyof S];
// the answer: the UI's type T reads the backend's S; the request: the UI's body T sends into the backend's S
type Reads<T, S> = [Unsent<T, S> | Misread<T, S>] extends [never] ? true : Unsent<T, S> | Misread<T, S>;
type Sends<T, S> = [Unsent<T, S> | Missent<T, S>] extends [never] ? true : Unsent<T, S> | Missent<T, S>;
// a failing check reads "Type '"<field>"' does not satisfy the constraint 'true'"
type Ok<T extends true> = T;

type Answer<F extends (...a: never[]) => Promise<unknown>> = NonNullable<Awaited<ReturnType<F>>>;
type Item<A> = NonNullable<A> extends readonly (infer E)[] ? E : never;
type Api = typeof UI.api;
type BrowseMany = Parameters<Api["browseMany"]>[0];
// a Browse card without the page's own `src`, which the backend neither sends nor reads
type Card = Omit<UI.Wallpaper, "src">;
// the Steam to-do with an entry in it: it never sends `finished`, which only tells the two apart
type TodoStep = Omit<Exclude<UI.SteamTodo, { finished: true }>, "finished">;

// the WS events: what the backend sends under each name (src/backend/Web/Events.cs; an event with several forms: all of
// them). One the UI handles and this doesn't name fails the compile too.
interface Events {
  "wallpaper-changed": B.EventsWallpaperChanged;
  "screens-changed": B.ScreensView;
  "settings-changed": B.AppSettings & { client?: string | null }; // its forms hold to AppSettings in `Checked` below
  "scene-crashed": B.EventsSceneCrashed;
  "scene-vram-stopped": B.EventsSceneVramStopped;
  "scenes-blocked": B.EventsScenesBlocked;
  "vram-hold": B.EventsVramHold;
  "pause-changed": B.EventsPauseChanged;
  "mute-changed": B.EventsMuteChanged;
  "tray-changed": Record<string, never>;
  "toggle-loop-current": B.EventsToggleLoopCurrent;
  "download-progress": B.EventsDownloadProgress & B.EventsDownloadProgressWorkshop;
  "unsub-progress": B.EventsUnsubProgress & B.EventsUnsubProgressEnd & B.EventsUnsubProgressFailed;
  "steam-todo": B.SteamTodoFinishedAnswer; // and with an entry in it: `TodoStep`
  "subscribe-progress": B.EventsSubscribeProgress;
  "library-synced": B.EventsLibrarySynced;
  "hidden-changed": B.HiddenItemsState;
  "library-item-changed": { path: string; client?: string } & B.LibraryItem;
  "scene-loudness-progress": B.EventsSceneLoudnessProgress;
  "library-ops": B.LibraryOpsOpsAnswer;
  "import-failures": B.ImportFailuresAnswer;
  "playlist-changed": B.EventsPlaylistChanged;
  "steam-qr": B.EventsSteamQr;
  "workshop-favorites": B.EventsWorkshopFavorites;
  "steam-signed-in": B.SteamOpsStatusAnswer;
  "steam-status": B.SteamOpsStatusAnswer;
  "steam-cooldown": B.EventsSteamCooldown;
  "steam-qr-error": B.EventsSteamQrError;
  "steam-qr-cancelled": null;
  "steam-login-code": B.EventsSteamLoginCode;
  "steam-login-error": B.EventsSteamLoginError;
  "steam-login-cancelled": null;
}
type Payload<N> = Extract<LiascapeEvent, { type: N }>["payload"];
// true, or each payload field the UI reads that isn't sent (or is of another kind), as "<event>.<field>"
type EventMisreads = { [N in LiascapeEvent["type"]]: Reads<Payload<N>, Events[N]> extends true ? never : `${N}.${Reads<Payload<N>, Events[N]> & string}` }[LiascapeEvent["type"]];

export type Checked = [
  // WS events: every payload; then the parts of one, and the settings the backend changes by itself
  Ok<[EventMisreads] extends [never] ? true : EventMisreads>,
  Ok<Reads<NonNullable<Payload<"workshop-favorites">["loading"]>, B.WorkshopFavoritesProgress>>,
  Ok<Reads<B.EventsSettingsChangedVolume, B.AppSettings>>,
  Ok<Reads<Omit<B.EventsSettingsChangedSources, "client">, B.AppSettings>>,
  Ok<Reads<B.EventsSettingsChangedFolders, B.AppSettings>>,
  // library
  Ok<Reads<UI.LibraryItem, B.LibraryItem>>,
  Ok<Sends<UI.LibraryItem, B.LibraryItem>>,
  Ok<Reads<Item<UI.LibraryItem["fontStandIns"]>, B.FontStandIn>>,
  Ok<Reads<UI.LibraryOp, B.LibraryOpsOpAnswer>>,
  Ok<Reads<UI.ImportScan, B.FolderImportOpsScanAnswer>>,
  Ok<Reads<UI.FoundItem, B.FolderImportOpsFoundAnswer>>,
  Ok<Reads<Item<UI.ImportScan["skipped"]>, B.FolderImportOpsSkippedAnswer>>,
  Ok<Reads<Answer<Api["importFailures"]>, B.ImportFailuresAnswer>>,
  Ok<Reads<Answer<Api["importFailuresSeen"]>, B.ImportFailuresAnswer>>,
  Ok<Reads<UI.ImportFailure, B.ImportFailuresFailedAnswer>>,
  Ok<Reads<UI.LinkTarget, B.LinkImportOpsResolved>>,
  Ok<Reads<UI.WatchedFolder, B.WatchedFolder>>,
  Ok<Reads<Answer<Api["sceneLoudnessStatus"]>, B.SceneLoudnessOpsStatusAnswer>>,
  Ok<Reads<Item<Answer<Api["sceneLoudnessStatus"]>["failed"]>, B.SceneLoudnessOpsFailedAnswer>>,
  Ok<Reads<UI.ScenePropsResp, B.AppOpsScenePropsAnswer>>,
  Ok<Reads<UI.SceneProp, B.ScenePropertiesPropRow>>,
  Ok<Reads<UI.SceneFile, B.ScenePropertiesFileRow>>,
  Ok<Reads<Item<UI.SceneProp["options"]>, B.SceneComboOption>>,
  Ok<Reads<NonNullable<UI.LibraryItem["screens"]>[string], B.OnScreen>>,
  Ok<Reads<Answer<Api["libraryPerScreen"]>, B.ServerHostPerScreenAnswer>>,
  Ok<Reads<Answer<Api["undo"]>, B.ServerHostUndoAnswer>>,
  Ok<Reads<Item<Answer<Api["undo"]>["failed"]>, B.ServerHostNotRestoredAnswer>>,
  Ok<Reads<Answer<Api["undoDepth"]>, B.ServerHostUndoDepthAnswer>>,
  Ok<Reads<Answer<Api["trash"]>, B.ServerHostTrashAnswer>>,
  Ok<Reads<Item<Answer<Api["trash"]>["failed"]>, B.ServerHostNotRemovedAnswer>>,
  Ok<Reads<UI.TrashItem, B.LibraryTrashRow>>,
  Ok<Reads<UI.TrashPlaylist, B.TrashedPlaylistsRow>>,
  Ok<Reads<Answer<Api["trashed"]>, B.LibraryTrashListing>>,
  Ok<Reads<Answer<Api["restoreTrashed"]>, B.AppOpsTrashRestoreAnswer>>,
  Ok<Reads<Item<Answer<Api["restoreTrashed"]>["restored"]>, B.AppOpsTrashRestored>>,
  Ok<Reads<Item<Answer<Api["restoreTrashed"]>["failed"]>, B.AppOpsTrashKept>>,
  Ok<Reads<Item<Answer<Api["restoreTrashed"]>["restoredPlaylists"]>, B.AppOpsPlaylistRestored>>,
  Ok<Reads<Item<Answer<Api["restoreTrashed"]>["failedPlaylists"]>, B.AppOpsPlaylistKept>>,
  Ok<Reads<Answer<Api["deleteFromSource"]>, B.ServerHostDeleteFromSourceAnswer>>,
  Ok<Reads<Item<Answer<Api["deleteFromSource"]>["failed"]>, B.ServerHostNotRemovedAnswer>>,
  Ok<Reads<Answer<Api["workshopUnsubscribe"]>, B.WorkshopSubOpsUnsubscribeAnswer>>,
  Ok<Reads<Item<Answer<Api["workshopUnsubscribe"]>["failed"]>, B.ServerHostNotRemovedAnswer>>,
  Ok<Reads<Answer<Api["hide"]>, B.ServerHostHiddenAnswer>>,
  Ok<Reads<UI.HiddenState, B.HiddenItemsState>>,
  Ok<Reads<UI.HiddenUnreadAnswer, B.ServerHostHiddenUnreadAnswer>>,
  Ok<Reads<UI.HiddenStartedOver, B.ServerHostHiddenStartedOverAnswer>>,
  Ok<Reads<UI.HiddenEntry, B.HiddenItemsEntry>>,
  Ok<Sends<Parameters<Api["importFound"]>[0], B.FolderImportOpsImportFoundReq>>,
  Ok<Sends<Parameters<Api["editWatched"]>[0], B.FolderImportOpsWatchedReq>>,
  Ok<Sends<Parameters<Api["preview"]>[0], B.ServerHostPreviewReq>>,
  Ok<Sends<Parameters<Api["open"]>[0], B.ServerHostOpenReq>>,
  Ok<Sends<UI.HideEntry, B.ServerHostHideReq>>,
  Ok<Sends<UI.PreviewsSeen, B.PreviewBackfillSeenBody>>,
  // the library's small answers; a download's and a link import's fields beside the item's
  Ok<Reads<Answer<Api["importFound"]>, B.ServerHostQueuedAnswer>>,
  Ok<Reads<Answer<Api["sceneLoudnessEstimate"]>, B.ServerHostQueuedAnswer>>,
  Ok<Reads<Answer<Api["sceneLoudnessCancel"]>, B.ServerHostCancelledAnswer>>,
  Ok<Reads<Answer<Api["librarySync"]>, B.ServerHostSyncedAnswer>>,
  Ok<Reads<Answer<Api["duration"]>, B.ServerHostDurationAnswer>>,
  Ok<Reads<Answer<Api["libraryClearCrash"]>, B.ServerHostCrashClearedAnswer>>,
  Ok<Reads<Answer<Api["libraryClearCrashAll"]>, B.ServerHostCrashesClearedAnswer>>,
  Ok<Reads<Answer<Api["libraryRedownload"]>, B.RedownloadOpsResult>>,
  Ok<Reads<Answer<Api["download"]>, B.LibraryItem & B.ServerHostImportedAnswer>>,
  Ok<Reads<Answer<Api["importLink"]>, B.LibraryItem & B.ServerHostImportedAnswer>>,
  // the preview clips
  Ok<Reads<UI.ClipInfo, B.ClipStoreInfoAnswer>>,
  Ok<Reads<UI.ClipQualities, B.ClipStoreQualitiesAnswer>>,
  Ok<Reads<UI.ClipQualityInfo, B.ClipStoreQualityInfo>>,
  // Browse's results and their detail
  Ok<Reads<Card, B.WallpaperResult>>,
  Ok<Sends<Card, B.WallpaperResult>>,
  Ok<Reads<UI.BrowseLine, B.BrowseOpsManyLine>>,
  Ok<Sends<BrowseMany, B.BrowseOpsManyReq>>,
  Ok<Sends<Item<BrowseMany["asks"]>, B.BrowseOpsManyAsk>>,
  Ok<Sends<NonNullable<BrowseMany["list"]>, B.WorkshopList>>,
  Ok<Sends<UI.BrowseSort, B.BrowseSort>>,
  Ok<Reads<Answer<Api["detail"]>, B.WallpaperDetail>>,
  Ok<Reads<UI.Source, B.ServerHostSourceAnswer>>,
  Ok<Sends<UI.WorkshopFilter, B.WorkshopFilter>>,
  // playlists
  Ok<Reads<Answer<Api["playlistState"]>, B.CustomPlaylist>>,
  Ok<Sends<Answer<Api["playlistState"]>, B.CustomPlaylist>>,
  Ok<Reads<UI.PlaylistSettings, B.PlaylistSettings>>,
  Ok<Sends<UI.PlaylistSettings, B.PlaylistSettings>>,
  Ok<Reads<Answer<Api["deletePlaylist"]>, B.ServerHostPlaylistDeletedAnswer>>,
  Ok<Reads<Answer<Api["renamePlaylist"]>, B.ServerHostPlaylistRenamedAnswer>>,
  Ok<Reads<Answer<Api["playPlaylist"]>, B.ServerHostPlayAnswer>>,
  Ok<Reads<Answer<Api["playFrom"]>, B.ServerHostPlayAnswer>>,
  Ok<Reads<UI.TransitionEffect, B.TransitionServiceEffect>>,
  Ok<Reads<UI.TransitionUniform, B.TransitionServiceEffectUniform>>,
  // player state
  Ok<Reads<Answer<Api["current"]>, B.ServerHostCurrentAnswer>>,
  // Steam and the Workshop: the sign-in, the to-do (idle: `finished` alone), the sidebars' community pieces, favourites
  Ok<Reads<Omit<Answer<Api["steamStatus"]>, "cooldownAsked" | "cooldownAt">, B.SteamOpsStatusAnswer>>,
  Ok<Reads<NonNullable<Answer<Api["steamStatus"]>["found"]>, B.SteamOpsFoundAnswer>>,
  Ok<Reads<Answer<Api["steamAppPresence"]>, B.ServerHostAppPresenceAnswer>>,
  Ok<Reads<Answer<Api["openSteamPage"]>, B.ServerHostOpenPageAnswer>>,
  Ok<Reads<Extract<UI.SteamTodo, { finished: true }>, B.SteamTodoFinishedAnswer>>,
  Ok<Reads<TodoStep, B.SteamTodoAnswer>>,
  Ok<Reads<TodoStep["current"], B.SteamTodoCurrentAnswer>>,
  Ok<Reads<Exclude<Awaited<ReturnType<Api["steamTodoAction"]>>, void>, B.ServerHostUseSteamAppAnswer>>,
  Ok<Reads<Answer<Api["workshopQueue"]>, B.ServerHostQueueAnswer>>,
  Ok<Reads<UI.WorkshopSubState, B.WorkshopSubOpsStateAnswer>>,
  Ok<Reads<UI.OneOffRoute, B.WorkshopDownloaderOneOffRoute>>,
  Ok<Reads<Answer<Api["workshopSubscribe"]>, B.WorkshopSubOpsSubscribeAnswer>>,
  Ok<Reads<Answer<Api["workshopUnsubscribeKeep"]>, B.WorkshopSubOpsKeepAnswer>>,
  Ok<Reads<UI.WsCreator, B.SteamCommunityProfile>>,
  Ok<Reads<Answer<Api["workshopFavorite"]>, B.WorkshopSocialOpsFavoriteAnswer>>,
  Ok<Reads<Answer<Api["workshopSetFavorite"]>, B.WorkshopSocialOpsFavoriteSetAnswer>>,
  Ok<Reads<Answer<Api["workshopComments"]>, B.WorkshopSocialOpsCommentsAnswer>>,
  Ok<Reads<Answer<Api["workshopPostComment"]>, B.WorkshopSocialOpsCommentsAnswer>>,
  Ok<Reads<UI.WsComment, B.SteamCommunityComment>>,
  Ok<Reads<Pick<UI.FavoritesState, "signedIn">, B.WorkshopSocialOpsSignedOutAnswer>>,
  Ok<Reads<UI.FavoritesState, B.WorkshopSocialOpsFavoritesAnswer>>,
  Ok<Reads<NonNullable<UI.FavoritesState["loading"]>, B.WorkshopFavoritesProgress>>,
  Ok<Reads<Answer<Api["workshopDetails"]>, B.WorkshopSocialOpsDetailsAnswer>>,
  Ok<Reads<UI.WsCounts, B.WorkshopSocialOpsCountsAnswer>>,
  Ok<Reads<Answer<Api["workshopBase"]>, B.WorkshopSocialOpsBaseAnswer>>,
  Ok<Reads<Answer<Api["workshopPresets"]>, B.WorkshopSocialOpsPresetsAnswer>>,
  // settings' own answers
  Ok<Reads<Answer<Api["playerStatus"]>, B.PlayerStatusAnswer>>,
  Ok<Reads<NonNullable<Answer<Api["playerStatus"]>["scenes"]>, B.PlayerStatusScenesAnswer>>,
  Ok<Reads<NonNullable<Answer<Api["playerStatus"]>["vram"]>, B.PlayerStatusVramAnswer>>,
  Ok<Reads<Answer<Api["cacheSize"]>, B.ServerHostCacheSizesAnswer>>,
  Ok<Reads<UI.CacheSize, B.AppOpsCacheSize>>,
  Ok<Reads<Answer<Api["clearCache"]>, B.ServerHostCacheClearedAnswer>>,
  Ok<Reads<UI.CacheCleared, B.AppOpsCacheCleared>>,
  Ok<Reads<Answer<Api["featureHealth"]>, B.ServerHostFeaturesAnswer>>,
  Ok<Reads<UI.Theme, B.AppTheme>>,
  Ok<Reads<UI.FeatureHealth, B.FeatureHealthFeature>>,
  Ok<Reads<UI.AutostartStatus, B.AutostartStatus>>,
];
