---
paths:
  - "src/backend/Helpers/LibraryService.cs"
  - "src/backend/Helpers/LibraryStore.cs"
  - "src/backend/Helpers/Presets.cs"
  - "scripts/test-presets.sh"
  - "src/backend/Helpers/SceneProperties.cs"
  - "src/backend/Helpers/SceneLoudnessPlanner.cs"
  - "src/backend/Helpers/DownloadHelper.cs"
  - "src/backend/Helpers/ImportService.cs"
  - "src/backend/Helpers/FolderScanner.cs"
  - "src/backend/Helpers/LivelyPackage.cs"
  - "src/backend/Web/FolderImportOps.cs"
  - "src/backend/Web/ImportFailures.cs"
  - "src/backend/Web/FolderWatch.cs"
  - "src/backend/Web/LinkImportOps.cs"
  - "src/backend/Helpers/LinkImport.cs"
  - "scripts/test-folder-import.sh"
  - "src/backend/Helpers/WorkshopUnsubQueue.cs"
  - "src/backend/Models/LibraryItem.cs"
  - "src/backend/Web/LibraryFactsOps.cs"
  - "scripts/test-library-facts.sh"
---

# Library

Root `~/.local/share/liascape/library/<source>/<key>/` — every item is its own folder; per-source metadata in
`<source>/index.json` (`LibraryStore`, one `LibMeta` per key). Why behind the choices here: `docs/decisions.md` § Library.

## Layout and identity
- Identity = the folder name: `<id>` for `workshop/` and `local/`, `<name>` for web sources and `imported/`.
- `local/<id>` is a symlink into the user's Wallpaper Engine folder (Steam owns the bytes); `workshop/<id>` is an owned copy ("Download without subscribing").
- "Unsubscribe without deleting" (`LibraryService.KeepOwnCopy`) turns a `local/<id>` link into an owned copy at the same path, copied through a staging folder under `.trash` and swapped in for the link before the unsubscribe is queued; never moved to `workshop/<id>`: the path is the item's identity (playlist, playing item, sidebar), and the reconcile of direct downloads would swap a `workshop/<id>` copy back to a link and delete it while Steam's folder still exists. So test "is it a link", never "is it under `local/`", for "Steam owns it". Subscribed again (auto-import on), the copy gives way to a link at the same path once Steam's folder is whole (`LibraryService.RelinkOwnCopies`). Guard: `scripts/test-steam-signin.sh` § 3 i.
- A scene's play path IS its folder (no `.scene` marker): `PlayerHelper.IsScenePath` = no media extension. Scene-ness on load: index `IsScene`, else `project.json` `type:"scene"`, else a preset (§ Presets), else a `scene.pkg`.
- Deleting a `local/<id>` item unlinks the symlink only; never delete inside the WE folder ourselves.

## The index (`Helpers/LibraryStore.cs`)
- Every index write is a read-modify-write under the one lock + `FileLock` on `index.json.lock`: `SetMeta`, `Remove`, or `UpdateIndex`. `SaveIndex` is private; never `LoadIndex`, work, and save that copy. Guard: matrix `race:indexLostUpdate`.
- `LoadIndex` re-reads the file each call (no cache): other processes write it. A pass over many items (a program's items) reads
  inside `using (LibraryStore.ReadScope())`: one read per index on that thread, its metas for reading only. Guard:
  `scripts/test-settings-latency.sh` § Play of the whole library.
- `ReadIndex` reads entry by entry: an entry this build can't read (a field of the wrong type) is left out of the answer, named once in the log and in feature health (`library-index`), and every save writes it back byte for byte (`LibIndex.Unread`; `SetMeta` saves nothing for its key). Never drop, rewrite or normalise one, except when the user deletes or trashes its item (`LibraryStore.DropEntry`; a trash saves it for its Undo). Guard: `scripts/test-library-facts.sh` § 8.
- An `index.json` that isn't a JSON object (a syntax error, a top-level array or `null`; only a missing file is an empty index) reads as empty and is never written over: the next write sets it aside whole as `index.json.bad-<time>` before a fresh index starts (`LoadForWrite`; a failed move refuses the write), named in the log and in feature health until the user deletes it. Guard: `scripts/test-library-facts.sh` § 9.
- An `index.json` that can't be read at all (an IO error, no permission) is never taken for an empty one by a writer: `LoadForWrite` refuses the write (`UpdateIndex` / `SetMeta` answer false, nothing written; `/library/volume` and `/library/speed` 409 `{error}`; a trash throws, the item stays and `failed` names it), named once in the log and in feature health (`library-index`) until a read works again. Guard: `scripts/test-library-facts.sh` § 10 (index.json a link to `/proc/self/mem`: EIO even as the namespace's root).
- Serialize `WhenWritingNull`: an absent `volume`/`speed`: the global; a save drops one equal to it.
- `Locate` refuses a `..` segment.
- A listing never deletes: imports run beside it. Guard: `test-folder-import.sh` § meanwhile.

## Per-item overrides
- A playback path reads an override as it is on the source's place, `LibMeta.At(place)`: `LibMeta.Screens` goes over the item's own (`docs/player/adapter-screens.md` § A wallpaper set per screen). Guard: self-test `ItemPlaceAssertions`.
- After saving an override, apply it live (`PlayerHelper.ApplyOverrideLive`).
- A scene's crash mark (`Crashed`) is set by `PlayerHelper.OnSceneBroken` (on an entry kept as it is, held for the run instead: `LibraryService.CrashedKept`, which every reader of the mark asks; Guard: player-selftest `KeptEntryCrashAssertions`) and lifted only by the user (`POST /library/clear-crash` → `LibraryService.ClearCrashed`: field-level, writes only an entry that carries it; then `LiascapePlayerProgram.PushItem` so a rotation's skip flag follows, and `library-item-changed {hasCrashed: false}`). Settings → Housekeeping's "Clear crash marks" lifts every mark through `POST /library/clear-crash-all` (`AppOps.ClearAllCrashes`: `AppOps.ClearCrash` per marked item, never a loop of its own; answers `{cleared: n}`). Every gate (Apply, the pickers, the program's `skip`) reads the index fresh. Guard: `scripts/test-item-actions.sh`, probe-sidebar `lib:clearCrash:*`, probe-settings `crash:*`, probe-filters `lib:crashed`.

- A Workshop item an interrupted Steam download left empty (`LibraryService.DownloadIncomplete`: `project.json` there but empty or not a JSON object, or its main file or `scene.pkg` there with 0 bytes; only `workshop/` and `local/`) lists as `downloadIncomplete` and never plays: `PlayerHelper.UnplayableReason` refuses Apply, play-from and a playlist of only such items with why, and `IsSkippedPath` / a program item's `skip` pass it by, all read fresh. Its sidebar's Redownload is `POST /library/redownload` (`src/backend/Web/RedownloadOps.cs`, the download mode's order: § Workshop downloads in `sources-steam.md`). Guard: `scripts/test-item-actions.sh` § incomplete, probe-sidebar `lib:incomplete*`.

- A file rewritten at the same path (Steam downloading an item again, a Redownload) must show at once: every item carries `filesVersion` (`LibraryService.FilesVersionOf`: its pictures' and own file's size + write time) and the UI puts it in that item's media URLs (`fv`, ignored by the backend, whose caches key on the write time); a Workshop item's folder changed on disk (`Web/ItemFilesWatch.cs`, on FolderWatch's watchers over `workshop/` and the folders `local/<id>` links point into) broadcasts `library-item-changed` with the fields that changed (`filesVersion`, `downloadIncomplete`, …; a base made whole or empty: its presets' `presetReason` too, and the rotation's skip flags), or `library-synced` when its play path or kind changed. Never a second watcher. A scenetexture's `file` in the scene-props answer carries the same stamp (`version`), which its tile's URL puts in `fv`; a preset's stamp and its folder's watched signature also cover its `files/` (its slots' pictures), and an open sidebar's `ScenePropsEditor` reads its properties again when its item's `filesVersion` changes. Guard: `scripts/test-item-actions.sh` § files changed, probe-sidebar `lib:thumbFollows`, `lib:sceneFile:replaced`, `lib:sceneFile:updated`.

## Loudness
- Videos: measure once with ffmpeg `loudnorm` pass 1 (`EnsureLoudnessAsync`, all four values or `loudnessSkip`); play with ONE fixed gain (`LoudnormAf` → `volume=<g>dB`), `g = min(target − I, −1 − TP)`. Never use `loudnorm` at playback — it falls back to dynamic mode and pumps.
- Scenes: `sceneLoudness[<fingerprint>] = {estimate, live}` + `sceneLoudnessFp` (the current audio configuration). An estimate never displaces live data; the applied `loudnessI`/`loudnessTP` moves only by ≥ 0.5 LU within one configuration. Merge rules: `MergeSceneLoudness`, `MergeSceneEstimate`; how the player applies them: `.claude/rules/backend/player-adapter.md` § Scenes and loudness.

## Scene properties (`Helpers/SceneProperties.cs`)
- Overrides live in `LibMeta.SceneProps` in WE's own encoding (bool, number, colour `"r g b"` 0–1, combo key string, text); a value equal to the default drops the key. Validate with `SceneProperties.Coerce`.
- Parse defensively: skip anything malformed, never throw. Render labels as plain text (strip HTML), never as HTML.
- `Visible(condition, values)`: an unevaluable condition → shown.
- They apply live (`SceneProperties.PlayerMap`).
- A preset: scene defaults → preset values → the card's tweaks. `ForItem(<preset>)` = its base's properties with the
  preset's values as their `Default` (`WithPreset`: only a value of the type's saved JSON kind that `Coerce` accepts;
  the rest drop alone) and the scene's own as `SceneDefault`; its tweaks live in the preset's own `SceneProps` (equal to
  the preset's value → dropped). `PlayerMap` sends the preset's values, never the scene's defaults. Its loudness is its
  own: estimated on the base's folder with that merged map, stored under the preset's path (`SceneLoudnessPlanner.Estimate`).
  Guard: `scripts/test-presets.sh` § 2.
- A `scenetexture` the user picks (`POST /library/scene-props` with the file's full path; `AppOps.SetSceneFile`) is
  copied first into `<data>/scene-files/<pick id>/<its name>` (`src/backend/Helpers/SceneFiles.cs` `Take`: a PNG, JPEG
  or GIF by its header and extension, ≤ 64 MiB; also an MP4 / M4V / WebM / MKV / MOV video when the scene's
  `general.supportsvideo` is true, `SceneProp.TakesVideo`; the copy checked again), and the override names the copy,
  never the user's file: `Coerce` takes only `""`, the default or a path `SceneFiles.IsStored` accepts. A pick folder
  no index entry's (one kept as it is too, and a set-aside `index.json.bad-*` by its id) or trash `.meta.json`'s override names is deleted (`SceneFiles.Sweep`: after every scenetexture save
  and reset, and at `serve` start; it reads the indexes, the trash, then the indexes again, so keep `Trash` writing its
  entry before the index drops it and `RestoreBatch` deleting a saved entry only once the index has it back, and deletes nothing when a trash or an
  Undo overlapped its reads: `LibraryService.Moves`); a copy and its save, and a sweep, hold `SceneFiles.Gate`. `file` / `directory` are web wallpapers'
  (a scene never reads them): listed as unsupported, with that reason. Why: `docs/decisions.md` § "Copy a picked scene
  file into Liascape's own folder". Guard: player-selftest `SceneFileAssertions`, `scripts/test-presets.sh` § 2 picked
  files.

## Presets (Wallpaper Engine's format, from real Workshop items)
- Recognise a preset by its `project.json`: no `type` key, a `preset` object and a `dependency`; never by `type` (WE
  writes none) or a `Preset` tag (`project.json`'s `tags` hold only a genre: `Unspecified`, `Music`, `Anime`).
  Fixtures: `scripts/test-fixtures/presets/<presetId>/`.
- Its keys: `dependency`, `preset`, `preview`, `tags`, `title`, `visibility`, and sometimes `description`,
  `contentrating`, `ratingsex`, `ratingviolence`, `snapshotformat`, `snapshotoverlay`. No `file`, `general`,
  `workshopid`, `version` or `scene.pkg`: a preset folder can't play on its own.
- `dependency` = the base item's Workshop id, digits as a JSON string.
- `preview` names its own preview (`preview.jpg` or `preview.gif`) in the preset folder.
- `preset` maps a property name to its value in the base scene's own `general.properties` encoding (§ Scene
  properties): `bool` true/false or 0/1 (any other number = its type changed: dropped), `slider` a number (float
  noise kept, `0.89999998`), `color` `"r g b"` 0–1, `combo` the option's value string, `textinput` a string.
- A `scenetexture` value is `"files/<name>"`, relative to the preset folder (its `files/`), or `""`; resolve it
  against the preset folder, never the base's. `files/` holds only what those values name; it overlays no base file.
  PNG, JPEG or GIF, or a video (an MP4 where the base has an image slot: WE plays it there, e.g. 2843309472).
  `WithPreset` takes it only as a relative path with no `..` to an image or video file (`ImageExtensions`,
  `VideoExtensions`: the core's lists) whose real path is inside the preset's real folder, and `PlayerMap` sends that
  absolute path (the core loads it into the slot; its size caps are the core's) and no other file path but a pick's
  (§ Scene properties; `SceneProp.PresetImage`: a scene's own default naming a file is never sent); anything else
  sends nothing (the base's texture). Guards: player-selftest `PresetImageAssertions`, `scripts/test-presets.sh` § 2
  preset images, preset videos.
- `preset` also carries WE's own per-wallpaper settings that are not scene properties: `_d0` (`null`), `alignment*`,
  `rate`, `wec_*` (colour correction), and when the base supports them `audioprocessing`, `cameraparallax`, `volume`,
  `wcc_*`. A base property the preset lacks (saved against an older base) keeps the base's value.
- Steam's tags (not `project.json`'s) carry `Preset` plus the base's type tag (`Scene` or `Web`), and never
  `Wallpaper` / `Customizable`; Steam lists the base as the item page's one "Required items" link.
- In the library (`Helpers/Presets.cs`): a preset is its own scene item (`IsScene`, `isPreset`); its identity is its
  own folder, never the base's. A `preset` object with a missing or non-digit `dependency` is still a preset (greyed);
  the WE auto-import brings in only one with a digit `dependency`, and only with `AllowScenes` on.
- A preset added from a place on this PC (Browse's "Wallpaper Engine (Local)", a folder import, a watched folder) brings
  its base from that same place the way the preset came, through ONE helper (`PresetDownloads.AddBaseFromAsync`; the
  route's own `add`: that source's `/download`, or the import's link / copy and watched mark): a base the library has is
  reused; one there that isn't a scene is never added, and its kind lands in `LibMeta.BaseKind` (the reason) only when
  that folder's own `project.json` names the id (a folder name is a guess); none there → "Needs its base scene". Steam's downloads: `.claude/rules/backend/sources-steam.md` § Workshop downloads.
- Find the base by Workshop id at every ask (`Presets.BaseDirOf`: `local/<id>`, else `workshop/<id>`, else the
  `imported/` entry whose `WorkshopId` is the id); never keep its path or a link target: the base's form changes at the
  same path (`KeepOwnCopy`, `RelinkOwnCopies`).
- Reasons (`presetReason`, exact text), first match wins (`Presets.StatusFor`): no base id or its own id → "Its preset
  file names no base scene"; `LibMeta.BaseKind` (the download's) not `scene`, while no scene base of that id is in the
  library (a saved kind never outlives a scene base landing) → "Its base is a(n) {kind} wallpaper, not a scene"; no base folder (or one with no kind yet) → "Needs its base scene"; the base folder a preset or a video → the
  same "Its base is a …" (never resolved through another preset). `baseTitle` = the base's own title, else `LibMeta.BaseTitle`. Guard: `scripts/test-presets.sh` § 1.

## Steam tags, trailers and frame sizes (`Web/LibraryFactsOps.cs`)
- One background pass, single-flight, kicked after the startup sync, `/library/sync`, an import and a download. It writes each fact field-level (`UpdateIndex`) and asks only for what an item doesn't have yet: never on every launch.
- Tags and trailers: ONE `GetDetails` over Steam's client protocol for every Workshop item missing either (`Helpers/SteamWorkshopDetails.cs`, up to 1000 ids a request: measured, docs/decisions.md § "Ask Steam for a whole library's details in one request"). A Workshop item's id is its index `workshopId`, else its `local/` or `workshop/` folder name.
- Cache per item: tags → `tags` (never asked again; never written over a download's); no such public item → `tagsCheckedAt` (asked again after 30 days); a trailer → `youtubeUrl`; none → `trailerCheckedAt` (re-check after 30 days); couldn't ask → store nothing (never save "can't tell" as "none"). Only a trailer falls back to reading the Workshop page (through `SteamGate`).
- Frame size: read only for an item whose Steam tags carry no resolution — ffprobe for a video or image (rotation applied), a scene's `general.orthogonalprojection` (scene.json, loose or in scene.pkg); `frameSize` + `frameSizeOf` (the file's size + mtime: a changed file is read again), one ffprobe at a time. `LibraryService.Build` adds its Workshop resolution tag (`WorkshopTags.ResolutionTagOf`) to the item's tags.
- Steam's tags beat project.json's (`Build`): its age rating and resolution tag too. Guard: `scripts/test-library-facts.sh`, matrix probe-filters `lib:steamTags`.
- Size on disk (the Library sidebar's size pill): measured in the same pass, never on a request (`GET /library` reads `diskBytes`) — the bytes of the regular files under the item folder's real path (a `local/<id>` link measured at Steam's folder), never through a link inside it, a hard-linked file once (`statx` dev + inode); `diskBytes` + `diskBytesOf` (the real path + the newest write time of the folder and its direct entries: a moved link or a changed item is measured again). Guard: `scripts/test-library-facts.sh` § 7, probe-steam `lib:ws:size`.

## Trash, delete and Delete from Source
- An item's folder is `LibraryStore.ItemDir`, never the media file's parent: `project.json` may name a file in a sub-folder, which through a `local/<id>` link is Steam's own. Guard: `scripts/test-item-actions.sh` § sub-folder.
- Trash moves the item folder to `.trash/<batchId>/…` with a `<key>.meta.json` (the whole `LibMeta`, a kept entry's JSON text as `Raw`, or neither for an item with no entry yet: Undo brings back only the folders a record names); Undo (`RestoreBatch`) replays it, a kept entry byte for byte (`LibraryStore.PutKeptEntry`). Guard: `scripts/test-library-facts.sh` § 8. Nothing empties the trash today (`AppOps.PurgeTrash` has no caller).
- An Undo deletes an item's saved entry only once its folder is in the library and its entry is in the written index (`LibraryStore.UpdateIndex`'s `written`), and a batch only once it is empty. What can't be read, moved or written stays in the batch, still a step on the Undo stack (`AppOps.StepLeft`: on top, under older ones once it failed again) and in the answer's `failed`; it goes on no playlist bar and isn't in `paths`. Its unsubscribe stays taken back if Steam hadn't done it, else it is blocked again until an Undo brings the item back and subscribes it. A link moves as a link both ways, its target there or not: `Directory.Exists` is false for a dead one, so ask `IsSymlink` too. With neither in the trash the entry alone goes back, as restored. An item the library got again meanwhile stays with the old entry's details, and the old copy goes, but only when the new one has every file of it (path, size, readable: `LibraryService.NotIn`); else it waits in the trash, `failed`. Guard: `scripts/test-item-actions.sh` § undo fails, `scripts/test-steam-signin.sh` § 2, probe-hidden `undo:fails`.
- What holds a trashed item's name is the same item only by its id or source (`LibraryService.SameItem`): `local/` and `workshop/` keys are Workshop ids; every other source's come from titles, which an import takes once the trash frees them, so there the live entry's `sourceUrl` (else `workshopId`) must equal the saved one's. Another item (no entry, another source, a link whose target is gone) keeps its folder, link and entry untouched; the trashed one stays in the batch, `failed` with `nameTaken`, never deleted or renamed (`docs/decisions.md`). Deleting the holder puts the waiting step over that delete's own (`AppOps.Trash`), so the next Undo brings the old one back. Guard: `scripts/test-item-actions.sh` § undo fails, probe-hidden `undo:taken`.
- An item's index entry stays until its `<key>.meta.json` is written and its folder moved, both under the index lock: when either fails `LibraryService.Trash` throws with the index unwritten, the saved entry removed, and the files, scene-slot pictures and a held crash mark untouched (one already gone is no failure), and `/library/trash`, `/workshop/delete-from-source` and `/workshop/unsubscribe` name it in `failed` (the UI's error modal says so; a Delete from source queues its unsubscribes held through the whole trash and takes a failed item's back out, so no drain sends it; the UI puts a failed item back on the playlist bar, `app/ui/lint/trash-keep.mjs`). Guard: `scripts/test-item-actions.sh` § trash fails, `scripts/test-steam-signin.sh` § 2 (presets), probe-hidden `undo:readFails`, `unsub:failed`.
- Delete keeps the Steam subscription. With `AutoAddWeWallpapersToLibrary` on (the default) a subscribed Workshop item (GET /library `subscribed`: `WorkshopSubOps.MarkSubscribed`, the Browse toggle's rule) has no plain Delete in the UI, or the next import brings it back: its Delete is Unsubscribe (Delete from Source) and "Unsubscribe without deleting" (`/workshop/unsubscribe-keep`); the library's own copy deletes plainly. Guard: probe-steam `side:unsub:*`.
- Delete from Source = queue the unsubscribe (`WorkshopUnsubQueue`, `~/.config/liascape/workshop_unsub.json`: `Pending` / `Blocked`) + trash; the backend sends it after a 5 s Undo window (`SteamOps.DrainAfterUndoWindow`; an Undo inside it never reaches Steam), never the UI. Never delete the Workshop folder ourselves: Steam removes it after the unsubscribe; `Blocked` keeps auto-import from resurrecting it meanwhile.
- Auto-import snapshots `pending ∪ blocked` once per pass (`SnapshotBlockedSet`), never a per-folder check.
- Undo of a Delete from Source re-subscribes when Steam already unsubscribed it (`Withdraw` → `Unsubscribed` → `WorkshopDownloader.ResubscribeAsync`). Guard: `scripts/test-steam-signin.sh` § 3.
- An Undo the backend accepts always wins over the drain: a drain claims each id right before it reaches Steam (after its turn at the Steam client; `WorkshopUnsubQueue.Claim`) and Undo takes a batch's ids back in one step under the same lock (`Withdraw`). Withdrawn first = never sent; claimed first = Undo answers `ok: false` with "Too late to undo…", changes nothing and keeps the batch (Undo again once Steam answered). Never check pending, then send. Guard: `scripts/test-steam-signin.sh` § 3 i. "an Undo while…".

## Folder import and watched folders
- One scanner for both (`Helpers/FolderScanner.cs`): a folder with a `project.json` is one WE item (scene, preset, or video whose file is there), never looked into; a loose video / gif / picture is one item; other folders recurse. Each real folder once (link loops), dot-entries and the library skipped, an unreadable folder reported. It only lists, and reads `project.json`, `LivelyInfo.json` and a `.zip`'s list of files.
- A preset (`Presets.Read`) scans as a scene item (`preset`, `baseWorkshopId`), gated by "Play scenes" like one, and imports as its own preset item at `imported/<name>` (§ Presets). After a batch, each preset it added brings its base from the same tree by Workshop id (`Result.WeFolders`: every WE item folder's id, unsupported ones too) through `AddBaseFromAsync`, linked or copied like the batch: the dialog's scanned folders (`/library/import-found` `roots`, only a root holding a ticked path), a watch's own scan (never one still being written: its next pass). Never one the user unticked (the dialog sends `skip` watched or not; a watch's `Skip`): the preset then needs its base scene. Never a Steam subscription, nor any base while "Play scenes" is off. A base that turns up later in a watched folder comes in as any scene and the presets' base pass (`PresetBases`) refreshes a rotation's skip flags. Guard: `scripts/test-folder-import.sh` § presets.
- A Lively Wallpaper package (a folder or `.zip` with `LivelyInfo.json` at its root; `Helpers/LivelyPackage.cs`) is one item, never looked into: a video, gif or picture imports through `ImportService.ImportLivelyAsync` (a folder's file linked or copied, a zip always unpacked into a copy), anything else is in the scan's `skipped` with its reason, never an error. It is untrusted: a zip is refused whole for a path out of it, a link, a file twice or too many, and its size cap counts the bytes written, never only what the zip states; never extract by an entry's own name, run, open or fetch what a package names. Write the reader from Lively's wiki only (GPL-3.0: never open or port its source); the wiki gives `Type` only for an application, so the file's name decides the kind. Guard: `scripts/test-folder-import.sh` § lively, probe-import `import:lively`.
- Import shows the scan first (`/library/scan`); only the ticked paths land (`/library/import-found`, identified again). "Already in your library" = the same source (`SourceUrl` `import:<path>`) or Workshop id.
- An item whose real path is inside a Steam Workshop folder (`WorkshopDownloader.SteamWorkshopRoots`: the WE folder setting, standard / Flatpak / snap Steam, every `libraryfolders.vdf` library) is a subscription (`Found.Subscription`): never imported, linked or copied, by the dialog, `/library/import-found` or a watch; the dialog lists it apart, disabled ("From your Steam subscriptions"), naming the WE auto-import as its way in. Steam deletes its files on an unsubscribe. Guard: `scripts/test-folder-import.sh` § steam, probe-import `import:steam`.
- Everything lands in `imported/<name>`: a link to the source (a WE folder's link is the item folder; a file's is `<key>.<ext>`) or a copy (a WE folder through a staging folder under `.trash`). A re-import keeps the item's form. An item can be a link to the user's own folder whatever its index entry names, so write under `imported/<key>` only through `ImportService.Replace` or after checking the item is no link (guard: `scripts/test-folder-import.sh` § linked), and make a new item's folder with `LibraryService.MakeNewDir`, never a check and then `Directory.CreateDirectory`, which is content with a link made in between (guard: scraper-selftest "a name taken meanwhile: …"). Never move one under `local/` or `workshop/`: those mean Steam's folder.
- An imported item's Workshop id counts as in the library for the WE auto-import too (`LibraryService.ExistingWorkshopIds`): subscribing to it adds no `local/<id>` beside it; the imported one stays the item, Steam's folder only the subscription's. Once it is deleted the next pass links Steam's folder. Guard: `scripts/test-folder-import.sh` § subscribed.
- Delete or trash through `LibraryService.TryDeleteDir`: a link is unlinked, never deleted through. Never write, move or delete a user's source. Guard: `scripts/test-folder-import.sh` § delete.
- Watched folders (`AppSettings.WatchedFolders`, `Web/FolderWatch.cs`): inotify, debounced, plus a periodic pass; a file younger than the stable time waits. Every import runs through `FolderImportOps`' one gate. Items carry `LibMeta.WatchedFrom` + `SourceSig`; a deleted or trashed one joins the folder's `Skip`.
- A source gone from its watched folder removes the item only when it is a link (`AppOps.Trash(…, undoable: false)`: the playlist follows); a copy stays, unmarked. Nothing leaves while the folder is missing, reads as empty, or the source sits under an unreadable folder. Why: `docs/decisions.md` § "Remove only the link when a watched folder's file goes". Guard: `scripts/test-folder-import.sh` § watch.
- An import that doesn't end in the library goes through `ImportFailures.Report` with a reason in plain words (never an exception's or ffmpeg's text: that is the log's), a batch's together; the error modal names them on every tab until the user closes it (`docs/decisions.md` § "Name failed imports in the error modal until it's closed"). A watched folder's file that can't come in as it is (`ImportRefused.Final`) is told and tried once until it changes. Guard: `scripts/test-folder-import.sh` § failed, probe-import `import:failed:*`.

- An import cut off by the backend's end goes on at the next start: `.claude/rules/backend/state-files.md` § Pending imports.

## Import from a link (`Web/LinkImportOps.cs`, `Helpers/LinkImport.cs`)
- Map the link purely (`LinkImport.Map`) to its source and item, then take that source's own download path, never a second downloader: a Workshop item and a web source's page through `ServerHost.DownloadResultAsync` (`/download`'s: the chosen download mode and its refusals, nothing else; a page's address in its Browse cards' exact form, the detail named from the page by `SitePage.PageName`, else from its address), a file straight from a server through `DownloadHelper`'s link fetch into `imported/` by `ImportService` (`take`, the address as `sourceId`). An unknown site's answer decides: a video or picture is that file, a page is "That site isn't supported…". "Already in your library" = an item with that source id or Workshop id (nothing fetched). Fetch rules: `.claude/rules/backend/api.md` § Security. Guard: scraper-selftest "link: …", `scripts/test-item-actions.sh` § link, probe-import `import:link:*`.

## WE auto-import
- `LibraryService.SyncWallpaperEngine` creates `local/<id>` links + index entries; it runs at `serve` start (then WS `library-synced`) and in `liascape restore` before playback. Steam's tags for what it adds: § Steam tags, trailers and frame sizes.
- With `AutoAddLibraryToPlaylist` on, new items join the playlist and `LastSession` mid-session.
