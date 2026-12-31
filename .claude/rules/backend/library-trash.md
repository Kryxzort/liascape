---
paths:
  - "src/backend/Helpers/LibraryTrash.cs"
  - "src/backend/Helpers/TrashedPlaylists.cs"
  - "app/ui/src/components/TrashDialog.tsx"
  - "app/ui/src/components/trashEntries.ts"
  - "scripts/test-trash-view.sh"
---

# The deleted wallpapers' and playlists' list

Settings → "Deleted wallpapers and playlists" lists what is in the library's trash and brings it back, also after a restart
(`LibraryTrash`, `AppOps.RestoreTrashed`, GET `/library/trash`, POST `/library/trash/restore`). How a delete fills the
trash and what Undo does: `library.md` § Trash, delete and Delete from Source.

- It only lists and restores: no emptying, no "delete forever". No path deletes a wallpaper's files from the trash: an Undo of
  one the library has again puts the saved details onto that one (when it has every file of the old) and leaves the deleted copy in the list
  (`LibraryService.RestoreAll`). Guard: `scripts/test-trash-view.sh` § copies.
- Where the library has only a link to the same wallpaper (Steam's folder, which goes with an unsubscribe; a drive that is away),
  an Undo and a restore bring the deleted folder back in the link's place, with the deleted one's entry
  (`LibraryService.LinkInPlace` / `Swap`: one `RENAME_EXCHANGE`; without it three moves, the link waiting as `.<key>.link` beside
  the record). The link is unlinked last, never what it leads to; `Mend` ends or takes back a swap cut short. A folder in the library is never replaced.
- A Workshop item never comes back beside itself in the other Workshop folder (`LibraryTrash.InOther`), an Undo's neither, unless
  both were deleted together. Only a link there that leads nowhere goes for it, and the bars name the one that came back
  (`DropDeadOther`, `AppOps.ForLinks`). Guard for both: `scripts/test-trash-view.sh` § link in its place.
- The user picks one copy of several: it leaves every Undo step (`AppOps.OutOfSteps`) and the other copies' records become
  `ListOnly` (`LibraryTrash.Supersede`), so no Undo, another process's neither, puts their details onto it.
- Stricter than Undo about a taken name: whatever else stands under it keeps it, a newer copy of the same item and an index
  entry without a folder too. The trashed one stays as it is and `blocked` / `reason` say why.
- The move refuses an existing target (`LibraryService.MoveNew`, `renameat2` with `RENAME_NOREPLACE`): a download makes its
  folder outside the index lock, so a check before the move proves nothing. Guard: `scripts/test-trash-view.sh` § between.
- Every restore, Undo's too, runs under `LibraryService.Restoring` (one at a time over all processes), so a wallpaper comes
  back once. Guard: `scripts/test-trash-view.sh` § once.
- A request names batch, source and key (`LibraryTrash.Valid`), never a path; a bad name refuses the whole request (400).
  Guard: `scripts/test-trash-view.sh` § refused.
- Not listed: staging, a record whose folder is gone, a batch that is a link. A record
  that can't be read is listed with why and stays. An older build's batch is listed from what it has.
- A trash that can't be read is a 500, never an empty list: the button in Settings says "Nothing deleted" only when a read said so.
- An index entry with no folder that equals the record's own holds no name (a delete cut short left it).
- `LibraryTrash.Mend` ends at serve's start what a kill cut short: a restore whose entry wasn't written, and a delete whose
  folder hadn't moved or whose entry is still in the index. Both leave a record whose folder is in the library (`Inode`); only a
  restore's says `Returning`, so write that (`LibraryTrash.Return`) before any move out of the trash, and take it back
  (`Stay`) when the folder stays. Guard: `scripts/test-trash-view.sh` § cut short, § delete cut short.
- A delete takes the index lock, not `Restoring`. So whoever writes an entry from a record, or drops or changes the record,
  judges it and moves its folder inside one hold of that source's index lock (`LibraryStore.UpdateIndex`); a verdict from
  before the lock may be a running delete's. Guard: `scripts/test-trash-view.sh` § list during a delete, § delete during an Undo.
- What the app removes for good on its own is judged again where it goes, under that lock, or a restore in between loses its
  files: a watched folder's link (`LibraryService.DeleteLink`), the incomplete copy a new download replaces
  (`RedownloadOps.ReplaceFiles`: the same folder with the same files). Anything else there stays. Guard:
  `scripts/test-folder-import.sh` § watch, `scripts/test-item-actions.sh` § incomplete.
- A batch's `places.json` holds where its items were on the bars, used while a bar is still the same: by its playlist's name, or
  for an unnamed one by what else was on it (`BarPlaces.Same`), in the run that deleted them too. An Undo uses them as
  well while the bar is the same, and the step's own numbers on another bar (`AppOps.PutBack`). `Order` is the bar's whole order with the ones deleted before, so restores in any order put each back
  beside its neighbours. A bar that loads another playlist naming a deleted one replaces that bar's places
  (`AppOps.KeepPlaces`). Guard: `scripts/test-trash-view.sh` § other bar.
- A delete that finds neither folder nor entry (a second one of the same wallpaper) makes no record, Undo step or places: the
  first delete's Undo has them. A batch's wallpaper that another process restored before the delete ended leaves no bar and no
  step either (`AppOps.TrashInto`: `inBatch`, `done`). Guard: `scripts/test-item-actions.sh` § the bar.
- The name in `places.json` is the one the playlist has now: a rename, a delete (its trash folder's key, no playlist's name), its
  way back and an unnamed bar's save under a name rewrite it in every batch (`LibraryTrash.NamePlaces` / `NameUnnamed`), so the
  places stay with the playlist they were on, and a new one under its old name gets nothing. Whoever reads places to use them, or
  writes them, holds `AppOps.HoldPlaylistOp` from reading the bar's name to the write; a running rotation is told after it
  (`ApplyBar`). Guard: `scripts/test-trash-view.sh` § renamed.
- Nothing holds that lock for long: another process waits 3 s for it (`FileLock`), then goes on without. A restore of many
  takes it in turns of 0.3 s, reading places and bars anew in each and telling the pages after it; an Undo is one index write.
  Work under it that is done for each batch or item never reads an index or lists all records each time (`LibraryTrash.GoneOf`).
  Guard: `scripts/test-trash-view.sh` § renamed "a long restore", "a restore killed between two turns".
- Comes back to the library alone, for it can't be told apart or is another playlist: a bar saved under a second name (a copy, the
  places stay the first one's); a bar whose saved playlist was deleted, also once it is saved again, until that playlist is
  back; an unnamed bar saved with other items than `BarPlaces.Same` asks for, or by a caller of `/playlist/save` that names no `screen`.
- A restore waits for the delete that is still filling its batch (`AppOps.WaitFilled`).
- A restored `local/` link that leads nowhere is pointed at Steam's folder of today (`LibraryTrash.Repoint`).
- Guard: `scripts/test-trash-view.sh`, probe-hidden `trash:`.

## Saved playlists in it (`src/backend/Helpers/TrashedPlaylists.cs`, `playlists` in both routes)
- `.trash/pl-<8 hex>/`: `playlist.json`, the saved file itself, and `deleted.json` (its name, when, the bars saved as it with what was
  on them), written before the file moves. Without a readable record it goes by the name in its own file and the folder's time.
- One comes back as an Undo of its delete brings it (`AppOps.RestorePlaylist`: byte for byte, resume points, bars, tray) but never
  beside another of its name: that one refuses it, where an Undo takes a free name. Its Undo step goes with it. A bar gets the name
  back only while it is unsaved and still holds something of what it had.
- A delete, rename, Undo and restore of a saved playlist run one at a time over all processes (`AppOps.HoldPlaylistOp`).
- With wallpapers in one request, what was deleted last comes back first: a bar's name is what tells a wallpaper its bar.
- Guard: `scripts/test-saved-playlists.sh` § trash, probe-hidden `trash:playlist`.
