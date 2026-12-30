---
paths:
  - "src/backend/Models/AppSettings.cs"
  - "src/backend/Models/LastSession.cs"
  - "src/backend/Models/CustomPlaylist.cs"
  - "src/backend/Helpers/SettingsService.cs"
  - "src/backend/Helpers/PlaylistService.cs"
  - "src/backend/Helpers/PlaylistMoves.cs"
  - "src/backend/Helpers/AtomicFile.cs"
  - "src/backend/Helpers/FileLock.cs"
  - "src/backend/Helpers/DamagedFile.cs"
  - "src/backend/Helpers/JsonMerge.cs"
  - "src/backend/Helpers/HiddenItems.cs"
  - "src/backend/Helpers/MissedEdits.cs"
  - "src/backend/Helpers/ScreensService.cs"
  - "src/backend/Helpers/WorkshopUnsubQueue.cs"
  - "src/backend/Models/ScreenSetup.cs"
  - "src/backend/Web/PendingImports.cs"
  - "scripts/test-hidden.sh"
  - "scripts/test-settings-merge.sh"
  - "scripts/test-cross-process.sh"
---

# Settings, sessions and other shared state files

Files: `~/.config/liascape/settings.json` (`AppSettings`), `playlist_state.json` (the playlist bar, `CustomPlaylist`),
named playlists in `~/.local/share/liascape/playlists/` (`PlaylistService`: a rename never replaces another, a delete
goes to the library's trash with an Undo step, and every bar saved as it follows, each screen's own too: `AppOps.NameBars`;
each is logged for the player in `playlist-moves.json`, `PlaylistMoves`; what a bar held before an edit no player took waits
in `playlist-missed.json`, `MissedEdits`: written only then, gone once the player is seen to hold the edit or that rotation ends;
Guard: `scripts/test-saved-playlists.sh`), per-source library `index.json` (`.claude/rules/backend/library.md`),
the hidden cards `~/.local/share/liascape/hidden.json` (`src/backend/Helpers/HiddenItems.cs`: `Change` touches only the keys it names; a file
that doesn't parse is never written over, and set aside whole as `hidden.json.bad-<time>` only by the user's own "Start over"
(`StartOver`, POST `/hidden/start-over`), never by itself as the library index is: someone may hide a card so that others don't see
it; it is offered only while GET `/hidden`'s error says `damaged`; Guard: `scripts/test-hidden.sh`), the screens `~/.config/liascape/screens.json`
(`ScreensFile`, written only by `ScreensService.Update`).
The CLI, `serve` and the player-side processes all read and write them concurrently, but for the failed imports
`~/.local/share/liascape/import-failures.json`: `serve`'s alone (`src/backend/Web/ImportFailures.cs`), and the imports still to do, `~/.local/share/liascape/imports/`:
`serve`'s alone too, append-only (§ Pending imports).

## Writing
- Every settings write is field-level: `SettingsService.Update(s => s.Field = …)` or `Patch`. `Save` is private; never load, change and save a whole copy (it reverts what another writer saved meanwhile).
- Compute a step (a volume key's +5) INSIDE the mutate from what's saved, never from an earlier load. Guard: `scripts/test-cross-process.sh`.
- Write shared files atomically (`AtomicFile.WriteAllText`: temp + rename) and read them with a retried parse (`AtomicFile.ReadJson`). Never write a shared state file in place — a torn read loads C# defaults and the next save writes them back. Guards: matrix `race:settingsSaveLoad`, `race:playlistSaveLoad`, `race:indexSaveLoad`.
- A user's file that can't be read (`settings.json`, the playlist bars, the saved playlists, `screens.json`, `workshop_unsub.json`) reads as the
  defaults and stays as it is; the next save sets it aside whole as `<file>.bad-<time>` (`src/backend/Helpers/DamagedFile.cs`),
  never writes over it, and the feature health names it. Decide "damaged" in the read the save is made from
  (`DamagedFile.ReadToWrite`, under the lock, waits out an editor still writing), and hand `SetAside` to `AtomicFile` as
  `before`: a fresh file that can't be written moves nothing. One that can't be set aside refuses the save.
- Never put a JSON exception's message about such a file in a log, an answer or the feature health (it quotes the file, which
  can hold private values): say `DamagedFile.FaultOf`, the kind of fault and its line. A `settings.json` set aside is 0600.
  Guard for both: `scripts/test-cross-process.sh` § damaged settings, § nothing told, § damaged bars, § damaged screens, § a damaged queue.
- Cross-process locking: `FileLock` (`flock` on `<file>.lock`) inside the in-process lock (`PatchLock` for settings; the unsubscribe queue's `_gate`: the innermost of all, nothing under it takes another).
- A playlist bar is changed only through `AppOps.EditPlaylistState` / `SavePlaylistState`, a list a page or a Play sent through `SaveSentState` / `SaveSent`, which leave out what was trashed since (`PlaylistService.UpdateState`: read and written under its lock; its name alone: `NameState`). A saved playlist's delete, rename and Undo run whole under `AppOps._playlistOp`; the lock order is at its definition. Guard: `scripts/test-saved-playlists.sh` § late, § races.
- Accepted limits of the playlist bar:
  - A late save under an old name that a new playlist has by now counts as the new one.
  - After a backend restart an old name posted by a page still open isn't corrected (the old → new names live in one process).
  - An edit saved in the instant a playing wallpaper is deleted with no rotation running can be lost: the Play that follows saves the list it was given.
- Formats may change freely before the first release (`CLAUDE.md` § Hard rules): no migration or compatibility code. A removed setting's key loads as an unknown one and disappears on the next save.

## Pending imports (`src/backend/Web/PendingImports.cs`)
- One file per folder import: its request, synced to disk before `/library/import-found` answers, then one appended line per step; never rewrite the list per file. A last line cut short is dropped on load.
- Nothing lands twice: a `done` line, else the source in the library's index. An import names its key before it writes there (`ImportService`'s `placing`), so `ImportService.Mend` finishes or removes that one folder before the API answers; never remove an `imported/` folder just because it has no index entry.
- What the user deleted stays deleted: an import writes `in <source>` once the item is in the index (its card picture comes
  after), so a source with that line that the index lacks was deleted (`Batch.Deleted`): never imported again, a preset's base
  neither, nor told as failed. Ask it before any new way back into the library.
- What follows an import (its failures told, the playlist, the presets' bases, the folder watched) comes once, after its last item.
- A file the backend died on three times is told as failed; a quit doesn't count, and its folder's watch leaves it alone until it changes (the `state` line's signature).
- A watched folder's pass keeps its own record there (`Want.Pass`: unsynced, no list, deleted at its end) for the same
  three deaths, importing a file or looking into it (a folder or zip the scan opens that the library doesn't hold as it
  is; its state is then size and write time from a listing). A pass that finds nothing new writes nothing.
- `POST /library/import` and an import from a link answer their caller and aren't kept.
- Guard: `scripts/test-folder-import.sh` § cut off.

## Secrets
- `settings.json` holds no secrets. The Steam sign-in's tokens live in `Helpers/SecretStore.cs` (keyring, else `steam-auth.json`; `.claude/rules/backend/sources-steam.md`).
- `settings.json` and `steam-auth.json` are 0600 (`AtomicFile.WritePrivate`).

## Settings semantics that aren't obvious from the model
- Per-item volume/speed overrides live in the library index, not in settings (absent = follow the global).
- `SettingsLevel` (basic | standard | advanced | expert) is UI-only; the backend never reads it, and hiding a setting never resets it.
- Rotation fields (`Global*` and `PlaylistSettings.*`, used only when `OverrideGlobalSettings`): semantics in `.claude/rules/backend/player-adapter.md` § Rotation.
- `PauseWhenCovered`, `GlobalPlaylistStart` / `PlaylistStart`, `RotateWhileParked`, the GPU/VRAM settings, and `SceneFps` (the `scene_fps` of every output whose screen has none of its own, 0–480) are liascape-player props, all live.

## `LastSession`
- Written by `AppOps` on apply / random / next / play-playlist (a playlist's before its program loads, never by its own switches); replayed by `liascape restore` when the player shows nothing, or a playlist this session replaced (`.claude/rules/backend/player-adapter.md` § Program wiring).
- `POST /settings` preserves `LastSession` from disk whatever the body says (the UI posts a stale copy). `WatchedFolders` likewise: only `/library/watched` and `/library/import-found` edit it (`Web/FolderImportOps.cs`).
- It holds only the paths and whether they are a playlist (`Playlist`). A restored playlist takes its order, rotation, limits and transitions from the playlist bar (`playlist_state.json`) and the settings as they are then (`PlayerHelper.EffectiveRotation`), never a copy saved when it started: a live edit since changed them there. Guard: adapter IT "restore × a rotation changed since the playlist started". Its paths follow the bar's list at each edit (`AppOps.SessionFollows`; an emptied bar leaves them): an item removed or deleted since never comes back with a restore. Guard: `scripts/test-saved-playlists.sh` § session.
