---
paths:
  - "app/ui/src/api/**"
  - "app/ui/src/store/**"
  - "app/ui/src/settingsLevel.ts"
  - "app/ui/src/views/**"
  - "app/ui/vite.config.ts"
---

# UI state and backend API (`app/ui/src/api`, `app/ui/src/store`)

The backend's side of every contract: `.claude/rules/backend/api.md`. Why behind the choices here: `docs/decisions.md` § UI
and § Settings & state.

## Talking to the backend
- Every request carries the API token: `fetch` through `authHeaders()` (`jget` / `jpost` do), every src/WS URL through `withToken(url)` (`img`, `media`, `anim`, `still`, the transition preview URLs, `useEvents` do). A hand-built API URL or a direct `fetch` that skips them gets 401.
- The token arrives as `?token=`; `api/client.ts` keeps it in `sessionStorage` (`liascape_token`) and removes it from the address bar.
- Remote images go through `img(url)` (the `/img` proxy); local files through `media(path)`; a Browse card's thumbnail through `thumb(u)` (local path → `/media`, http(s) → `/img`).
- Every media URL (`img`, `media`, `clip`, `anim`, `still`) starts with `MEDIA` (the backend's media listener, the API's port + 1), never `API`: on `API` it would share the API's 6 browser connections and queue API calls behind it. Guard: matrix `browse:mediaPool`.
- `/media` serves only library / cache / Workshop-folder paths — keep test fixtures under the stack's cache dir.
- Links open in the user's browser (`target=_blank` / `window.open` → main.js); the window never navigates away from the app's origin.
- A poll keeps one request open at a time (`components/WallpaperBg.tsx`): one stacked per tick behind a slow backend fills the page's 6 connections to the API and queues every other call. Guard: probe-settings `bg:onePoll`.
- Mark `// API:` where the UI depends on a backend contract.
- A type for a backend reply is checked against the backend's own shape in `app/ui/src/api/backend.check.ts` (`Reads<UI, B.X>`), a request body where it is sent (`{ … } satisfies B.X`, or `Sends` there for a body the caller builds): `app/ui/src/api/backend.gen.ts` is written from the C# types, never by hand. Guard: `scripts/test-backend-api-shapes.sh`.

## The store mirrors backend-owned state
- Every settings save posts the WHOLE `settings`; merge backend-made changes (WS `settings-changed` → `mergeSettings`) and post `get().settings` at fire time, not a snapshot.
- `library-item-changed` carries only changed fields: spread them into the item (`itemChangedByBackend`), never default the missing ones. With this page's id as `client` it is the
  page's own save: it takes `scenePropsVersion` alone, its values may have moved on. Guard: probe-sidebar `lib:otherPage`.
- A change of a library item the page makes goes in with `patchLibraryItem` (`unsaved` while its save still waits) and its save
  through `saveItem`: a library read asked before the save answered never puts the old value back
  (`app/ui/src/store/itemEdits.ts`). Guard: `app/ui/lint/item-edits.mjs` (in `npm run lint`), probe-sidebar `lib:volume:close`.
- Every POST carries the page's `X-Liascape-Client` id (`CLIENT_ID`) so the page skips the echo of its own save (`playlist-changed`). A trash and an Undo send one for each bar they changed (`AppOps.SayBar`), so the bars of the other pages follow. Guards: `scripts/test-item-actions.sh` § bars told, probe-hidden `bar:elsewhere`.
- The playlist bar is the carousel selection's (`barTarget()`: a screen's own, All's for All and for a screen following it). Every read, save, load, name and delete of it goes through `app/ui/src/store/playlistBar.ts` (`bars`), never a direct `/playlist/state`; a change of the store's list, settings or name ends with `bars.edited()`. Guard: `app/ui/lint/playlist-bar.mjs` (in `npm run lint`), probe-screens `screens:bar:*`, probe-plbar `bar:heldRead`, `bar:waitingEdit`, `bar:oldRead`, `bar:lateSave`, `bar:saveFails`.
  - An edit belongs to the bar shown when it was made (`barOf`); the old bar stays under its own name until the picked one's list is here.
  - Each bar's saves go out in order, and it is read once they are in. An answer older than an edit never replaces it: the bar is read again once that edit is saved.
  - An answer asked before a rename, a delete, an Undo or another client's change is dropped once that one's own read is asked (`bars.sync()`): no edit here tells it is old.
  - What the backend does to several bars (a saved playlist's rename or delete, an Undo) waits for every bar's saves: `bars.saved()`, which throws when one can't be saved: do nothing then and say why.
  - An edit whose save fails stays: it is laid over every read of its bar and sent again with the next edit, read or waiting
    action (so when the socket is back up) and by a timer that backs off, said once when it goes on for 5 s. A refused one
    (4xx) is said and dropped, and the bar read again. Nothing waits for more than the one try.
- A screen's settings change only through the store's `patchScreen(id, patch, how)` (`app/ui/src/store/screenEdits.ts`), never a direct `/screens/{id}`: an edit belongs to the screen it was made on, whatever is open or selected when it is saved; a slider's drag is heard at once on that screen (`/preview {screen}`) and saved when it rests; a value the screen lost by following All is dropped, and a `/screens` answer older than an edit never puts the old value back. Guard: `app/ui/lint/screen-edits.mjs` (in `npm run lint`), probe-screens `screens:pop:saveAfterClose`, `screens:pop:follower`.
- What a wallpaper has on a screen is read and patched through `app/ui/src/components/itemPlace.ts` (`valueAt`, `savedAt`), the backend's order; a multi-selection's edit names no place. Guard: probe-screens `screens:item:*`.
- Whether scenes can play where a click would put them is the store's `scenesOff(state)`: one string with the reason, read once per grid (`Library.tsx`) and checked again by `applyItem`. Guard: probe-screens `screens:pop:scenes`.
- Trash/undo: a delete takes its items off the playlist bar before it asks (`bars.trashStart`) and ends with `bars.trashEnd`: the bar is read again, and an item that stayed is back on every bar it was taken off. A request that fails puts them back at once, then ends with the ones the library still has (done, only its answer lost): `bars.trashFailed`. That library read may be older than an Undo or another delete of the item: it never takes an item off a bar. Guard: probe-hidden `bar:failed`.
  - Only the backend knows whether an item under delete goes: the page hides it but a bar saved meanwhile still names it, in its place.
  - The newest delete of an item decides (`holds`): one that fails while another is under way hands it the places and shows nothing; an Undo (`bars.undo`, never a bare `api.undo`) ends every delete asked before it, one still unanswered too. Guard: `app/ui/lint/playlist-bar.mjs`, probe-hidden `bar:twice`.
- A removal or Undo whose request fails says so, never silently: the modal and each item's own Retry (`removalFailed`), an
  unsubscribe by its page the status line and that Retry, an Undo the status line. The reason is `whyFailed`'s. Guard: probe-hidden `bar:failed`.
- The Undo button's count comes from the answer that changed it: every backend answer that adds or takes an Undo step (a
  delete, a Delete from source, the Browse sidebar's Unsubscribe, a Hide, an Undo) carries `undo` `{depth, version}`
  (`AppOps.UndoDepth`), applied at once through `undoOf`, which drops an older `version`; never wait on a library read for
  it. A library read asked before the newest shown is dropped too (`libraryNewest`). Guard: probe-hidden `undo:heldReads`,
  `unsub:undo`, `hide:undoHeld`.
- A removal's or its Undo's words and cards (`cardsOff`, `cardsBack`) come from its answer too, never after the library read
  that follows (`rereadLibrary`), whose failure has its own place, the error modal; `failed` items stay, a failed unsubscribe's still
  subscribed. What went wrong goes in the modal (`setError`, which joins one already up), whole until it's read; the status
  line, which cuts a long sentence off and drops it after 5 s, says only what was done. Guard: probe-hidden `undo:cards`,
  `undo:readFails`, `undo:fails`, `undo:taken`, `unsub:failed`, `unsub:readFails`.
- ONE `resync()` (`readBackend`) reads everything the store mirrors, at start (retried while the backend is down) and on every WS reopen. Apply each piece as ITS read lands, only when it succeeded — never `[]` for a failed read, nothing from a pass a Retry replaced (`passGen`) — and never make the cards wait for a read they don't need: they wait for `/library`, `/hidden`, the settings and the themes alone (one that hangs: until `BACKEND_DOWN_MS`). A `/hidden` that a live backend refuses or leaves out past that bound (a backend not up yet is asked again, unsaid) shows no card in the Library and Browse but a message with Retry and Show them all (`hiddenGate`): never a hidden card silently. Browse's first load goes out once, from the pass, when the sources, the settings and `/hidden` are in (or `/hidden` given up on). Keep a local edit whose debounced save is pending (`settingsSavePending`; the bar: `app/ui/src/store/playlistBar.ts`). Guards: matrix `restart:backend`, `restart:midLibrary`, `restart:initDown`; probe-intro `intro:sideHang`, `intro:steamLate`, `intro:hiddenLate`, `intro:hiddenHang`, `intro:hiddenFail`, `browse:hiddenHang`, `browse:hiddenFail`, `browse:steamLate`, `browse:favLate`.
- A message on the Library's line lasts 5 s; one said with no time limit (`setStatus(words, false)`) stays until the code
  that said it ends it: opening the Library or emptying the selection ends only the selection's own words. What to click in
  Steam goes through `setTodoStatus` and ends with the Steam to-do; a `/steam-todo` read asked before the last `steam-todo`
  event changes nothing. Guard: probe-libops `bar:status:kept`, probe-select `lib:selWords`, probe-steam
  `steam:todoWords`, `steam:todoStale`, `side:unsub:copying`.
- The UI never guesses which item plays: the mark comes from `wallpaper-changed` (and `/current` for a Play that switches nothing; drop it if an event landed meanwhile). Guard: matrix `playlistMark:shufflePlay`.
- Play / play-from go through the store's `startPlay`: `playStarting` shows on the bar's Play before the request is sent and ends on the next `wallpaper-changed` of the screen it was pressed for, a refusal in the reply, or a resync. Guards: probe-plbar `bar:playPress`, `bar:playResume`.
- Ask `/current` only through `askCurrent()`: an answer applies while it is the newest asked and no `wallpaper-changed` landed since. The page asks once more when its first socket opens (`rereadPlaying`): the store's first reads race it. Guards: matrix `load:afterApply:*`.
- A Browse list reply belongs to its generation (`browseGen`): drop replies from an older `reload()`, and
  ask it no further page once the search, filter or ticks changed (`askPages`): its reload is on its way. Guard: probe-filters `src:typing`.
- Browse merges the sources ticked in its Sources section (`browseOn`, saved; a fresh install ticks only the first
  source shown) into one grid: one streamed `POST /browse/many` a page asks every source that needs one
  (`api.browseMany`), each source's lines land in its own buffer and `app/ui/src/store/browseMerge.ts` places them; a
  card that has been on screen never moves. A source still out after `HOLD_MS` (2 s), or 300 ms after an empty grid's
  first answer (`FIRST_MS`), is skipped, and its page merges into the part never on screen when it lands (`joinLate`;
  `sawCard`, from Browse's observer), never waiting for another source's next page under a grid seen to its end; a reload keeps the list shown until every source's first page is in or skipped,
  unless the new view shares no source with it, and a Refresh every source fails keeps it for the retry to replace
  (`docs/decisions.md` § "Merge Browse's sources into one grid that never moves a card you saw"). A source's own filters
  (the Workshop's, the WE folder's) filter only its cards; Hidden is Browse's own row over every source. Guard:
  probe-filters `src:*`.
- Steam's cooldown: the store's end (`steamCoolUntil`) comes only from the backend's `cooldownMs` (`/steam/status` reads,
  older than its last change dropped; WS `steam-cooldown`; a 429 through `noteSteamRefusal`); a refused read shows `app/ui/src/components/SteamCooldown.tsx`'s notice once per surface
  instead of its own error, and asks again at the end (`browseCooled`, `app/ui/src/hooks/useAfterCooldown.ts`). Guard: probe-steam `cool:*`.
- One request per page being downloaded (`dlRuns`): a download, a Redownload, or an import of its link, asked for while one runs joins it,
  so its Cancel stops all of it; an apply asked for meanwhile plays on the screen shown then, once it is in (a preset: once its
  base scene is in or failed too, `baseIn`). Guard: probe-libops `browse:dlTwice`, `browse:dlThenApply`, `browse:dlThenApply:base*`, `browse:dlThenLink`, `browse:redownload`.
- An item that can't play (`unplayableReasonOf`: a preset's `presetReason`, and every scene and preset while
  `scenesBlocked`) is greyed with the reason, and `applyItem` plays nothing and says why. Guard: probe-sidebar
  `lib:preset:needsBase`, `lib:scenesBlocked`.
- Removing a scene that library presets play (Delete, the Delete key, Delete and unsubscribe, the Browse sidebar's
  Unsubscribe) asks first through `app/ui/src/components/baseConfirm.ts` `confirmBaseRemoval`, naming how many; a preset's own delete
  never asks. Guard: probe-sidebar `lib:baseDelete`.
- The theme's colours are also kept in localStorage (`themeVars`, store `applyThemeVars`) for the next start's first frames only: `app/ui/index.html`'s first script applies them before the first frame (the page and the window's opening paint in the user's theme before the app's code or the backend answers); settings.json decides. Guard: probe-intro `look:theme`.
- The production origin is `http://127.0.0.1:<port>`; the shell reuses the last port (`LIASCAPE_PORT`, when it and the media port after it are free) so localStorage prefs survive a relaunch.

## Settings page
- `views/Settings.tsx` reads `GET /player-engine` (the player's scene and low-VRAM status) and `/health/features`; the control of a broken feature stays usable with a `WarnIcon`.
- Settings levels live in `src/settingsLevel.ts`; the backend never reads `settingsLevel`, and a hidden changed value shows the "tucked away" note, never a reset. A section none of whose rows show hides with them, never a lone heading (`Section` `bare` opts out: a section whose content isn't rows). Guard: probe-settings `levels:*`.
- Card previews: `previewOnHover` / `previewNotHovered` (Advanced rows "On hover" / "Not hovered") are orders of `video` / `gif` / `image`; Basic's "Card previews" picks a pair from `PREVIEW_PRESETS` (`components/mediaAssets.ts`) and reads "Custom" when none matches by what each list reaches (up to `image`); orders a preset names are never "tucked away". Guard: probe-cardpreview `cardpv:preset`.
- Rotation rows: one interval field labelled "Switch every" (timer) or "Minimum play time" (advance-on-end), durations through `components/PlayTimeInput.tsx`. Semantics: `.claude/rules/backend/player-adapter.md` § Rotation.

## Workshop filter
- The filter contract is `{sort, trendDays, include[], exclude[], featureMatch, genreMatch}`; a tag is in include XOR exclude (`store.setTagState`). UI-only pseudo-tags start with `@` (`@library`, `@favorites`: `views/localSet.ts` `LIBRARY_TAG` / `FAVORITES_TAG`, their one home) and are never sent. Changes go through `setBrowseFilter` (debounced reload).
- Type offers Preset only while presets can play (`store/index.ts` `presetsOn`: `allowScenes`; `workshopFilter.ts` `groupsFor(scope, presets)`), unticked by default; when they stop, the store's `presetsOn` subscription drops a ticked or hidden Preset from every scope and leaves a presets list for the whole Workshop. A preset item's Type facet is `preset` alone, never `scene` or `video` though Steam tags it with its base's type (`facetsOf`): Scene and Preset filter apart, as the Workshop's query does. Guard: probe-filters `filter:preset:*`, `lib:preset`, `local:wePreset`.
- The Workshop's lists (`wsList`, sent by `wireList` as `{kind, id, sort}` only): `creator` (a person's items) and `presets` (a scene's; its `scene` is the UI's own, for the presets' "Uses" row). Their one control is the Workshop column's Author / Presets of field (`components/WorkshopListFields.tsx`: shows the open list, a commit opens one, empty leaves it, Clear all too, the split button counts it); the sidebar's `CreatorRow` / `PresetsRow` fill it, never a top-bar pill (`docs/decisions.md` § "Pick a creator's or a scene's list in the filter column"). Guard: probe-steam `list:*`. A preset's "Uses" row (`BaseRow`) opens the base's Library card, else its Browse card through `showBrowseItem` (the list's own, else `browseExtra`), never a Steam page. Guard: probe-steam `ws:presets*`, `ws:presetBase`.
- The Yours rows are sets, not lists (`docs/decisions.md` § "Show Favourites and In my library as sets in the filter column"): a ✓ on the Workshop (`localSetOn()`) shows the local set (`views/localSet.ts` `buildLocalSet`: the algebra of the favourites `wsFavs` and the library's Workshop items with their `wsLibDetails`, then the open list, the filter's tags, its own search and its own sort `localSort`, saved as `wsLocalSort` apart from `browseFilter.sort`, never the trend sort), and `reload` / `loadMore` send no `/browse`; ✕ alone hides the set from the Workshop's pages (`hideSets`). The Library's Favourites row filters its items the same way (`byFavorites`). Guard: probe-steam `yours:*`, `lib:yours:*`.
- The favourites come from `GET /workshop/my-favorites` through `loadFavorites` only (one read at a time): `open` when Browse mounts or the Library shows with a Favourites row on and when a row turns on, `check` every 60 s while Browse shows and `appActive`, `none` on a newer `workshop-favorites` version. Signed out (`favoritesUsable`) the Favourites row is dimmed with "Sign in to Steam", its saved state kept but without effect, and it can only be cleared; clicked before Steam's status is known, a ✓ / ✕ is kept and takes effect once it is (the page shows before the status), or goes back with the reason when the status can't be read; a change of the usable sign-in (signed out, turned down, another account) drops `wsFavs` and any read on its way at once. Guard: probe-filters `wf:yours:*`, probe-steam `yours:check`, `yours:signOut`, `yours:steamLate`, `yours:steamUnknown`.
- The Library and the local WE folder (`supportsLocalFilter`) have their own filters (`FilterScope`: `libFilter`, `weFilter`, each saved under its own key), matched in the page by `localMatcher` with the Workshop's semantics, never sent; one scope's change never touches another's.
- The hidden cards (`hidden`, GET /hidden, WS `hidden-changed`) are per grid: the Library's by path, Browse's by page URL with the source and the card; a grid leaves them out and its column's Hidden row (`HIDDEN_TAG`, offered while the grid has one) shows only them, as a view of its own on Browse (`hiddenViewOn`: no `/browse`). Browse's Hidden row is its column's own (`FilterScope` `web`, `webFilter`), over every source the grid shows. `hideCards` goes on the backend's Undo stack, `unhideCards` doesn't. Guard: probe-hidden `hide:*`. A list that can't be read shows no card (`hiddenGate`, `components/HiddenUnread.tsx`); "Start over" is there only while the last read said the file is damaged (`hiddenDamaged`), never after a timeout, another read error or no answer. Guard: probe-intro `intro:hiddenDamaged`.
