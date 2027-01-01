using System;
using System.Collections.Concurrent;
using System.Collections.Generic;
using System.IO;
using System.Linq;
using Liascape.Helpers;
using Liascape.Models;
using Liascape.Player;

namespace Liascape.Web;

// A Workshop item whose files change in place: Steam downloading it again into the folder a local/<id> link points at, a
// Redownload swapping the library's own workshop/<id> copy. Its play path stays, so nothing else tells an open page: its card
// would keep the old picture (its media URLs carry LibraryItem.FilesVersion, which only a new item read brings) and an item
// that was "Download incomplete" would stay greyed until the next sync. FolderWatch's watchers on the folders those items live
// in (Roots) run Pass, which compares every Workshop item folder's direct entries (name, size, write time) with the last pass
// and sends each changed item's changed fields as library-item-changed; a running rotation's skip flag follows
// (LiascapePlayerProgram.PushItem). The first sight of a folder is only its reference, unless a page read the item before it
// (Served) and its files have changed since: that change is told too. A folder with a file younger than `stable` (still being
// written) waits for the next pass. Guard: scripts/test-item-actions.sh § files changed,
// --probe probe-sidebar.js lib:thumbFollows
public static class ItemFilesWatch
{
    private static readonly object _lock = new();
    // item folder → its entries' signature, the item as it was then built, and whether the index had it
    private static readonly ConcurrentDictionary<string, (string Sig, LibraryItem? Item, bool Indexed)> _seen = new(StringComparer.Ordinal);
    // item folder → the item as the first /library read since it came listed it, until a pass has seen it with its index entry
    private static readonly ConcurrentDictionary<string, LibraryItem> _served = new(StringComparer.Ordinal);

    // GET /library's answer: what the pages hold. A new item's files can change before the first pass over it (the watcher's
    // debounce), which alone would take the new files for the ones the pages show. No lock: a pass may hold it for long.
    public static void Served(IEnumerable<LibraryItem> items)
    {
        foreach (var i in items)
            if (LibraryStore.Locate(i.VideoPath) is { } at && at.Source is LibraryStore.Workshop or LibraryStore.Local
                && Path.Combine(LibraryStore.SourceDir(at.Source), at.Key) is var dir && !(_seen.TryGetValue(dir, out var s) && s.Indexed))
                _served.TryAdd(dir, i);
    }

    // Steam moved Wallpaper Engine to another of its libraries: the links into it follow (LibraryService.FollowMovedLinks), every
    // page lists the items again and a rotation plays them. FolderWatch asks before each pass over the items and every
    // periodic one, as a move can leave no event behind (a renamed library folder, a drive). → whether one followed.
    // Guard: scripts/test-library-facts.sh § 12
    public static bool Follow()
    {
        try
        {
            if (LibraryService.FollowMovedLinks(SettingsService.Load().WorkshopFolder).Count == 0) return false;
            EventBus.Broadcast("library-synced", new Events.LibrarySynced(0));
            LiascapePlayerProgram.PushItems();
            LibraryFactsOps.Kick("moved"); // their size on disk is kept with the folder it was measured at
            return true;
        }
        catch (Exception e) { Console.WriteLine($"library: following a moved Steam library failed: {e.Message}"); return false; }
    }

    // the library's own Workshop copies (workshop/), and every folder a local/<id> link points into (Steam's Workshop folders)
    public static IEnumerable<string> Roots()
    {
        var roots = new HashSet<string>(StringComparer.Ordinal);
        var own = LibraryStore.SourceDir(LibraryStore.Workshop);
        if (Directory.Exists(own)) roots.Add(own);
        foreach (var link in Dirs(LibraryStore.SourceDir(LibraryStore.Local)))
        {
            try
            {
                if (new DirectoryInfo(link).ResolveLinkTarget(returnFinalTarget: true) is { } target
                    && Path.GetDirectoryName(target.FullName) is { } parent && Directory.Exists(parent))
                    roots.Add(parent);
            }
            catch { }
        }
        return roots;
    }

    // one pass over every Workshop item; true = a changed folder was still being written (look again after `stable`). A folder
    // the index has no entry for yet (a download or a sync placing it, whose own end tells the pages) is only its reference:
    // building an item without its entry drops a folder whose media is missing (LibraryService.BuildItem), and a pass a
    // filesystem event started is no moment to judge that.
    public static bool Pass(TimeSpan stable)
    {
        lock (_lock)
        {
            bool unsettled = false;
            var alive = new HashSet<string>(StringComparer.Ordinal);
            foreach (var source in new[] { LibraryStore.Workshop, LibraryStore.Local })
            {
                var idx = LibraryStore.LoadIndex(source);
                foreach (var dir in Dirs(LibraryStore.SourceDir(source)))
                {
                    alive.Add(dir);
                    var (sig, young) = SignatureOf(dir, stable);
                    if (sig == null) continue;
                    bool seen = _seen.TryGetValue(dir, out var last), known = seen && last.Indexed;
                    if (known && last.Sig == sig) continue;
                    if (known && young) { unsettled = true; continue; }
                    var key = Path.GetFileName(dir);
                    if (!idx.ContainsKey(key)) { _seen[dir] = (sig, null, false); continue; }
                    var item = LibraryService.LoadOne(source, key);
                    var was = known ? last.Item : _served.GetValueOrDefault(dir);
                    bool changed = known || (was != null && was.FilesVersion != item?.FilesVersion);
                    if (changed && young) { unsettled = true; continue; }
                    _seen[dir] = (sig, item, true);
                    _served.TryRemove(dir, out _);
                    if (changed) Changed(was, item);
                }
            }
            HoldForTest();
            // not listed isn't gone: a folder that came after the listing may be on the pages already (Served), and what they
            // hold is what the next pass has to compare its files with
            bool Gone(string dir) => !alive.Contains(dir) && !Directory.Exists(dir);
            foreach (var gone in _seen.Keys.Where(Gone).ToList()) _seen.TryRemove(gone, out _);
            foreach (var gone in _served.Keys.Where(Gone).ToList()) _served.TryRemove(gone, out _);
            return unsettled;
        }
    }

    // tests only: while the file `LIASCAPE_TEST_ITEMS_PASS_HOLD` names exists (20 s at most), a pass waits here, its folders
    // listed and looked at, with `<file>.in` there as long as it does: an item can come in the middle of a pass on purpose
    static void HoldForTest()
    {
        if (Environment.GetEnvironmentVariable("LIASCAPE_TEST_ITEMS_PASS_HOLD") is not { Length: > 0 } hold || !File.Exists(hold)) return;
        File.WriteAllText(hold + ".in", "");
        for (int i = 0; i < 1000 && File.Exists(hold); i++) System.Threading.Thread.Sleep(20);
        File.Delete(hold + ".in");
    }

    // what an open page hears: the fields that changed, or a whole re-read when the item's play path or kind changed. Only what
    // changed since the last accepted pass: the half-written states it skips are no page's either, as Steam fills an item in its
    // downloads/ folder and commits it to content/ at the end, and a Redownload swaps a finished copy in (RedownloadOps).
    static void Changed(LibraryItem? was, LibraryItem? now)
    {
        if (now == null) return; // not playable (its media gone): the next sync drops it
        PreviewBackfill.Kick("an item's files changed"); // a Steam update, a Redownload: what was made is the old files'
        if (!now.IsScene) LibraryService.KickLoudnessForFiles(); // and so is what was measured
        if (was == null || was.VideoPath != now.VideoPath || was.IsScene != now.IsScene || was.IsPreset != now.IsPreset)
        {
            Console.WriteLine($"library: {now.VideoPath}: its files changed — every page reads the library again");
            EventBus.Broadcast("library-synced", new Events.LibrarySynced(0));
            LiascapePlayerProgram.PushItems();
            return;
        }
        var changed = new List<(string Field, object? Value)>();
        void Diff<T>(string name, T a, T b) { if (!EqualityComparer<T>.Default.Equals(a, b)) changed.Add((name, b)); }
        Diff(nameof(LibraryItem.FilesVersion), was.FilesVersion, now.FilesVersion);
        Diff(nameof(LibraryItem.DownloadIncomplete), was.DownloadIncomplete, now.DownloadIncomplete);
        Diff(nameof(LibraryItem.ThumbnailPath), was.ThumbnailPath, now.ThumbnailPath);
        Diff(nameof(LibraryItem.AnimatedThumbnailPath), was.AnimatedThumbnailPath, now.AnimatedThumbnailPath);
        Diff(nameof(LibraryItem.PresetReason), was.PresetReason, now.PresetReason);
        Diff(nameof(LibraryItem.Resolution), was.Resolution, now.Resolution);
        Diff(nameof(LibraryItem.AgeRating), was.AgeRating, now.AgeRating);
        if (!(was.Tags ?? []).SequenceEqual(now.Tags ?? [])) changed.Add((nameof(LibraryItem.Tags), now.Tags));
        if (changed.Count == 0) return;
        Console.WriteLine($"library: {now.VideoPath}: its files changed ({string.Join(", ", changed.Select(c => EventBus.Wire(c.Field)))})");
        EventBus.ItemChanged(now.VideoPath, [.. changed]);
        if (was.DownloadIncomplete == now.DownloadIncomplete) return;
        // whole or empty now: its rotation skip flag follows, and so do the presets it is the base of (their reason is its
        // state: "Its base scene's download is incomplete"), wherever they live in the library
        if (now.IsScene && !now.IsPreset && now.WorkshopId is { } id)
        {
            foreach (var p in LibraryService.LoadAll().Where(i => i.IsPreset && i.BaseWorkshopId == id))
                EventBus.ItemChanged(p.VideoPath, (nameof(LibraryItem.PresetReason), p.PresetReason));
            LiascapePlayerProgram.PushItems();
        }
        else LiascapePlayerProgram.PushItem(now.VideoPath);
    }

    // the folder's direct entries (through a local/<id> link) as one string; null = unreadable. `young`: one was written
    // within `stable`.
    static (string? Sig, bool Young) SignatureOf(string dir, TimeSpan stable)
    {
        try
        {
            var now = DateTime.UtcNow;
            bool young = false;
            var parts = new List<string>();
            foreach (var e in new DirectoryInfo(dir).EnumerateFileSystemInfos())
            {
                var t = e.LastWriteTimeUtc;
                if (now - t < stable) young = true;
                parts.Add($"{e.Name}\u0001{(e is FileInfo f ? f.Length : -1)}\u0001{t.Ticks}");
            }
            // a preset's picture slots (files/): replaced at the same path, they are a change of the item too. A files/
            // that can't be listed leaves them out, never the item's other changes. Guard: test-item-actions.sh
            // § files changed (an unreadable files/)
            var slots = Path.Combine(dir, "files");
            try
            {
                if (Directory.Exists(slots))
                    foreach (var f in new DirectoryInfo(slots).EnumerateFiles())
                    {
                        if (now - f.LastWriteTimeUtc < stable) young = true;
                        parts.Add($"files/{f.Name}\u0001{f.Length}\u0001{f.LastWriteTimeUtc.Ticks}");
                    }
            }
            catch (Exception e) when (e is IOException or UnauthorizedAccessException) { }
            parts.Sort(StringComparer.Ordinal);
            return (string.Join('\u0002', parts), young);
        }
        catch { return (null, false); }
    }

    static IEnumerable<string> Dirs(string dir) { try { return Directory.GetDirectories(dir); } catch { return []; } }
}
