using System;
using System.Collections.Generic;
using System.IO;
using System.Linq;
using System.Threading;
using System.Threading.Tasks;
using Liascape.Helpers;
using Liascape.Models;

namespace Liascape.Web;

// Importing what a folder holds (Helpers/FolderScanner.cs): the Library's Import (a picked folder or file, or one dropped on the
// window) scans first and the UI shows what it found (POST /library/scan); only what the user ticks lands (POST
// /library/import-found). A watched folder (Web/FolderWatch.cs) runs the same scan and the same import. Every import, a
// dialog's or a watch's, runs through one gate at a time: a folder added as watched while its first import runs never imports
// an item twice. What an import still has to do is on disk (PendingImports): the next start goes on with it.
// Progress: the top bar's line (LibraryOps "import"); what didn't come in, and why: ImportFailures.
// Guard: scripts/test-folder-import.sh
public static class FolderImportOps
{
    private static readonly SemaphoreSlim _gate = new(1, 1);
    private static int _queued, _done;

    [ApiShape] public sealed record ScanReq(List<string>? Paths);
    [ApiShape] public sealed record ImportFoundReq(List<string>? Paths, bool Copy, string? Watch, List<string>? Skip, List<string>? Roots);
    [ApiShape] public sealed record WatchedReq(string? Path, bool? Copy, bool Remove = false);

    public static string? Norm(string? p)
    {
        if (string.IsNullOrWhiteSpace(p) || p[0] != '/' || p.Contains('\0')) return null;
        try { return Path.TrimEndingDirectorySeparator(Path.GetFullPath(p)) is { Length: > 0 } n ? n : "/"; } catch { return null; }
    }

    // POST /library/scan {paths}: what each path holds (a folder scanned, a file identified), every item once.
    // the camelCase names are the wire's
    [ApiShape] public sealed record ScanAnswer(List<string> roots, List<string> folders, List<FoundAnswer> items, List<SkippedAnswer> skipped, List<string> unreadable,
        int unsupported, int duplicates, bool truncated, bool scenesOff, bool autoImport, List<string> watched, bool copy);
    public sealed record FoundAnswer(string path, string kind, string title, bool folder, string? workshopId, bool inLibrary,
        bool subscription, bool preset, string? baseWorkshopId, string dir);
    // a Lively Wallpaper package that can't be imported, and why
    public sealed record SkippedAnswer(string path, string title, string reason);

    public static ScanAnswer Scan(List<string> paths)
    {
        var known = FolderScanner.Known.Load();
        var s = SettingsService.Load();
        var items = new List<FoundAnswer>();
        var skipped = new List<SkippedAnswer>();
        var seen = new HashSet<string>(StringComparer.Ordinal);
        var unreadable = new List<string>();
        int unsupported = 0, duplicates = 0; bool truncated = false;
        var roots = new List<string>();
        foreach (var raw in paths)
        {
            if (Norm(raw) is not { } p) continue;
            var r = FolderScanner.Scan(p, known);
            roots.Add(p);
            unreadable.AddRange(r.Unreadable); unsupported += r.Unsupported; duplicates += r.Duplicates; truncated |= r.Truncated;
            skipped.AddRange(r.Skipped.Where(x => seen.Add(x.Path)).Select(x => new SkippedAnswer(x.Path, x.Title, x.Reason)));
            var baseDir = Directory.Exists(p) ? p : Path.GetDirectoryName(p) ?? "/";
            foreach (var f in r.Items)
            {
                if (!seen.Add(f.Path)) continue;
                var rel = Path.GetRelativePath(baseDir, Path.GetDirectoryName(f.Path) ?? baseDir);
                items.Add(new FoundAnswer(f.Path, f.Kind, f.Title, f.Folder, f.WorkshopId, f.InLibrary, f.Subscription, f.Preset, f.BaseId,
                    rel == "." ? "" : rel));
            }
        }
        // a folder already watched: the dialog offers no second watch of it
        var watched = s.WatchedFolders.Select(w => Norm(w.Path)).ToHashSet();
        return new ScanAnswer(roots, roots.Where(Directory.Exists).ToList(), items, skipped, unreadable, unsupported, duplicates, truncated, !s.AllowScenes,
            s.AutoAddWeWallpapersToLibrary, roots.Where(watched.Contains).ToList(), s.CopyFilesInsteadOfSymlinking);
    }

    // POST /library/import-found {paths, copy, watch?, skip?, roots?}: imports the ticked paths in the background (each
    // identified again: the dialog's list may be minutes old). `watch` = the scanned folder, from now on watched (link or copy:
    // `copy`), `skip` = what the user left unticked there, which the watch never imports. The folder joins the list once the
    // ticked items are in (its first pass then finds them there: nothing is imported twice). `roots` = the folders the dialog
    // scanned: a ticked preset's base scene is looked for there (only a root holding a ticked path). The dialog sends what
    // the user left unticked as `skip` whether or not it watches, and a preset never brings one of those as its base: the
    // user's untick wins, the preset then needs its base scene. Returns how many it queued.
    public static ServerHost.QueuedAnswer ImportFound(ImportFoundReq r)
    {
        var paths = (r.Paths ?? []).Select(Norm).OfType<string>().Distinct().ToList();
        string? watch = Norm(r.Watch);
        if (watch != null && !Directory.Exists(watch)) watch = null;
        var skip = (r.Skip ?? []).Select(Norm).OfType<string>().Distinct().ToList();
        var roots = (r.Roots ?? []).Select(Norm).OfType<string>()
            .Where(x => paths.Any(p => p == x || p.StartsWith(x.TrimEnd('/') + "/", StringComparison.Ordinal))).Distinct().ToList();
        if (paths.Count == 0) { if (watch != null) SetWatched(watch, r.Copy, Under(watch, skip)); return new(0); }
        Queue(PendingImports.Add(new(paths, r.Copy, watch, skip, roots)));
        return new(paths.Count);
    }
    private static List<string> Under(string root, List<string> paths) => paths.Where(x => x.StartsWith(root.TrimEnd('/') + "/", StringComparison.Ordinal)).ToList();

    // The imports the last run of the backend didn't end (PendingImports) go on as they were asked for: at startup, before the
    // watched folders' first passes (one of them may be the folder's own, with its link / copy choice).
    // Guard: scripts/test-folder-import.sh § cut off
    public static void CarryOn()
    {
        foreach (var b in PendingImports.TakeLeft())
        {
            Console.WriteLine($"import: going on with {b.Left.Count} of {b.Want.Paths.Count} the last run hadn't imported");
            Queue(b);
        }
    }

    private static void Queue(PendingImports.Batch b)
    {
        int queued = Interlocked.Add(ref _queued, b.Want.Paths.Count);
        LibraryOps.Set("import", "import", Interlocked.Add(ref _done, b.Ended), queued);
        _ = RunAsync(b);
    }

    private static async Task RunAsync(PendingImports.Batch b)
    {
        await _gate.WaitAsync();   // asked for on the caller's thread: imports keep the order they were queued in
        await Task.Yield();
        var w = b.Want;
        var failed = new List<ImportFailures.Failure>();
        try
        {
            try
            {
                var known = FolderScanner.Known.Load();
                // the scanned folders' Wallpaper Engine items by Workshop id, scanned only once a preset asks for its base
                Dictionary<string, string>? tree = null;
                string? BaseIn(string id)
                {
                    tree ??= TreeOf(w.Roots, known);
                    return tree.TryGetValue(id, out var d) && !w.Skip.Contains(d) ? d : null;
                }
                await ImportAsync(ToImport(b, known, failed), link: !w.Copy,
                    f => w.Watch != null && f.Path.StartsWith(w.Watch + "/", StringComparison.Ordinal) ? w.Watch : null, "import", BaseIn, failed, b);
            }
            catch (Exception e)
            {
                Console.WriteLine($"import: failed: {e.Message}");
                if (!PendingImports.Stopping)
                    foreach (var p in b.Left) { failed.Add(ImportFailures.Unknown(p)); b.LeaveOut(p); Step(1); }
            }
            if (PendingImports.Stopping) return;   // the next start goes on, tells the failures and watches the folder
            if (w.Watch != null)
                try
                {
                    // what landed and the user deleted before the folder was watched (Forget found no watch to tell) stays out too
                    var here = FolderScanner.Known.Load().Sources;
                    SetWatched(w.Watch, w.Copy, Under(w.Watch, [.. w.Skip, .. b.CameIn.Where(p => !here.Contains(p))]));
                }
                catch (Exception e) { Console.WriteLine($"watch: {w.Watch}: {e.Message}"); }
            ImportFailures.Report(failed, asked: true);
            b.Drop();
        }
        finally { _gate.Release(); EndIfIdle(); }
    }

    // A batch's paths still to import, each identified as its turn comes. What the library has meanwhile stays out (the dialog
    // shows it disabled; a second dialog may have imported it), and so does a Steam subscription (FolderScanner: the WE
    // auto-import's alone). One the last run was cut off in and that did land is imported once more: the same item at its key,
    // which gets what it still lacked (its card picture, its details). One the user deleted since it landed stays out.
    private static IEnumerable<FolderScanner.Found> ToImport(PendingImports.Batch b, FolderScanner.Known known, List<ImportFailures.Failure> failed)
    {
        foreach (var p in b.Left)
        {
            if (b.Deleted(p)) { b.Done(p); Step(1); continue; }
            if (b.GivenUp(p)) { failed.Add(ImportFailures.Stopped(p, b.StateOf(p))); b.LeaveOut(p); Step(1); continue; }
            if (!b.Try(p)) yield break;
            bool landed = b.WasCut(p) && known.Sources.Contains(p);
            var f = FolderScanner.Identify(p, known);
            if (f != null) b.Found(p, f.Sig);
            if (f != null && (landed || f is { InLibrary: false, Subscription: false })) { yield return f; continue; }
            if (f == null && landed) b.Done(p);
            else if (f is { InLibrary: true }) b.Had(p);
            else { failed.Add(f == null ? ImportFailures.NotFound(p) : ImportFailures.Subscription(f)); b.Failed(p); }
            Step(1);
        }
    }

    private static void Step(int n) { var d = Interlocked.Add(ref _done, n); LibraryOps.Set("import", "import", d, _queued); }
    private static void EndIfIdle()
    {
        if (Volatile.Read(ref _done) < Volatile.Read(ref _queued)) return;
        Interlocked.Exchange(ref _queued, 0); Interlocked.Exchange(ref _done, 0);
        LibraryOps.End("import");
    }

    // Imports each found item (call under the gate); `watchedFrom` marks an item a watch brought in, `baseIn` finds a preset's
    // base in the folder tree it came from (BringBasesAsync), `failed` takes what didn't come in, for the caller to report (a
    // preset's base that didn't is the preset's own to say: "Needs its base scene"). The library page hears `library-synced`
    // as items land (at most once a second) and once at the end; then every background pass an import kicks.
    // `batch`: the import these are from (the dialog's, a watched folder's pass), told of each one's end; what an earlier run of
    // it landed joins what follows the last item (the playlist, the presets' bases), and nothing follows while the app is closing.
    private static async Task<List<LibraryItem>> ImportAsync(IEnumerable<FolderScanner.Found> found, bool link, Func<FolderScanner.Found, string?> watchedFrom,
        string why, Func<string, string?> baseIn, List<ImportFailures.Failure> failed, PendingImports.Batch batch, DateTime? settledBefore = null)
    {
        var added = new List<LibraryItem>();
        var shown = DateTime.UtcNow;
        foreach (var f in found)
        {
            try
            {
                if (await ImportOneAsync(f, link, watchedFrom(f), batch) is { } item) { added.Add(item); batch.Done(f.Path); }
                else if (batch.Deleted(f.Path)) batch.Done(f.Path); // while its card picture was made: no failure to tell
                else { failed.Add(ImportFailures.Nothing(f)); batch.Failed(f.Path); }
            }
            // the app is closing, which ended its ffmpeg: still open in the batch's file, so the next start imports it once more
            catch (Exception e) when (PendingImports.Stopping) { Console.WriteLine($"import: {f.Path}: {e.Message}"); return added; }
            catch (Exception e) { Console.WriteLine($"import: {f.Path}: {e.Message}"); failed.Add(ImportFailures.Of(f, e)); batch.Failed(f.Path); }
            Step(1);
            if (DateTime.UtcNow - shown > TimeSpan.FromSeconds(1)) { shown = DateTime.UtcNow; EventBus.Broadcast("library-synced", new Events.LibrarySynced(added.Count)); }
        }
        if (PendingImports.Stopping) return added;
        added.InsertRange(0, FromLibrary(batch.LandedBefore));
        if (batch.TryBases())
        {
            await BringBasesAsync(added, link, watchedFrom, baseIn, settledBefore, batch, failed);
            batch.BasesDone();
        }
        if (PendingImports.Stopping) return added;
        AfterImport(added, why);
        return added;
    }

    // A preset can't play without its base scene, so each preset this import added brings its base from the same folder tree
    // (`baseIn`: its folder there by Workshop id) the way this import brings items: linked or copied, a watched folder's mark,
    // never a Steam subscription, never a file a watch still sees being written (`settledBefore`: its next pass brings it),
    // never while "Play scenes" is off (a scene the user can't play doesn't land only because a preset named it; the dialog
    // can't tick a preset then, a watch waits). The one helper every local way a preset arrives shares
    // (PresetDownloads.AddBaseFromAsync) reuses a base the library has and never adds one that isn't a scene (the preset
    // says what it is). Runs after the whole batch, so a base ticked or found beside its preset is imported once.
    // In a watched folder's pass a base is an item like any other: left out when it didn't come in as it is now (this pass
    // or one before), counted when the backend dies on it. A dialog's import counts all its bases as one item (TryBases).
    // Guard: scripts/test-folder-import.sh § presets, § cut off
    private static async Task BringBasesAsync(List<LibraryItem> added, bool link, Func<FolderScanner.Found, string?> watchedFrom,
        Func<string, string?> baseIn, DateTime? settledBefore, PendingImports.Batch batch, List<ImportFailures.Failure> failed)
    {
        foreach (var preset in added.Where(i => i.IsScene && Presets.Read(i.VideoPath) != null).ToList())
            await PresetDownloads.AddBaseFromAsync(preset, "its imported folder", baseIn, async dir =>
            {
                if (!SettingsService.Load().AllowScenes) { Console.WriteLine($"import: {dir}: a preset's base scene, not imported while Play scenes is off"); return; }
                if (FolderScanner.Identify(dir, FolderScanner.Known.Load()) is not { Subscription: false } f) return;
                if (batch.Deleted(f.Path)) return;
                if (settledBefore is { } c && f.Mtime > c) return;
                if (!batch.Want.Pass)
                {
                    if (await ImportOneAsync(f, link, watchedFrom(f), batch) is { } b) added.Add(b);
                    return;
                }
                if (failed.Any(x => x.Path == f.Path) || ImportFailures.Hopeless(f.Path, f.Sig)) return;
                if (batch.GivenUp(f.Path, f.Sig)) { failed.Add(ImportFailures.Stopped(f.Path, f.Sig)); return; }
                if (!batch.Try(f.Path, f.Sig)) return;
                try
                {
                    if (await ImportOneAsync(f, link, watchedFrom(f), batch) is { } b) { added.Add(b); batch.Done(f.Path); }
                    else { failed.Add(ImportFailures.Nothing(f)); batch.Failed(f.Path); }
                }
                catch (Exception e) { failed.Add(ImportFailures.Of(f, e)); batch.Failed(f.Path); throw; }
            });
    }

    // every Wallpaper Engine item folder under these folders by Workshop id (the first seen), Steam's own folders left out
    private static Dictionary<string, string> TreeOf(List<string> roots, FolderScanner.Known known)
    {
        var map = new Dictionary<string, string>(StringComparer.Ordinal);
        foreach (var root in roots)
            foreach (var (id, dir) in FolderScanner.Scan(root, known).WeFolders)
                if (!known.InSteam(dir)) map.TryAdd(id, dir);
        return map;
    }

    // the library's items from these sources (none for one the user deleted since)
    private static List<LibraryItem> FromLibrary(List<string> sources)
    {
        if (sources.Count == 0) return [];
        var from = sources.ToHashSet(StringComparer.Ordinal);
        var keys = LibraryStore.LoadIndex(LibraryStore.Imported).Where(e => FolderScanner.SourceOf(e.Value) is { } src && from.Contains(src))
            .Select(e => e.Key).ToHashSet(StringComparer.Ordinal);
        return LibraryService.LoadAll().Where(i => LibraryStore.Locate(i.VideoPath) is { Source: LibraryStore.Imported } at && keys.Contains(at.Key)).ToList();
    }

    private static async Task<LibraryItem?> ImportOneAsync(FolderScanner.Found f, bool link, string? watchedFrom, ImportService.ITold told)
    {
        void Mark(LibMeta m)
        {
            if (watchedFrom == null) return;
            // a changed video's loudness is the old file's: measured again (LibraryService.BackfillLoudnessAsync), and kept until
            // then. Said in the write that names the new file, so no crash loses it. A scene's applied value goes.
            if (m.WatchedFrom != null && m.SourceSig != f.Sig)
            {
                if (LibraryService.LoudnessOf(m) != null || m.LoudnessSkip == true) m.LoudnessFile = "";
                else m.LoudnessI = m.LoudnessTP = null;
            }
            m.WatchedFrom = watchedFrom; m.SourceSig = f.Sig;
            if (Mounts.TryOf(f.Path, out var on)) { m.DriveAt = on?.At; m.DriveId = on?.Id; m.DrivePlace = on?.Place; }
        }
        var item = await (f.Lively != null ? ImportService.ImportLivelyAsync(f, link, Mark, told)
            : f.Folder ? ImportService.ImportFolderAsync(f, link, Mark, told) : ImportService.ImportAsync(f.Path, f.Title, link, Mark, told: told));
        if (item != null) ImportFailures.CameIn(f.Path);
        return item;
    }

    // What every import kicks: the page re-reads the library, scenes get a loudness estimate, Steam's facts and frame sizes,
    // the cards' previews; with "Add new wallpapers to the playlist" on, the new items join it (Program.AddToPlaylist).
    private static void AfterImport(List<LibraryItem> added, string why)
    {
        EventBus.Broadcast("library-synced", new Events.LibrarySynced(added.Count));
        if (added.Count == 0) return;
        Program.AddToPlaylist(added.Select(i => i.VideoPath).ToList(), live: true);
        if (added.Any(i => i.IsScene)) SceneLoudnessOps.AfterImport(why);
        ScenePrewarmOps.Items(added, why);
        LibraryFactsOps.Kick(why);
        PreviewBackfill.Kick(why);
    }

    // ---- watched folders ----

    // POST /library/watched {path, copy?, remove?}: add a folder (or change its link / copy choice), or stop watching it.
    // Stopping leaves every item it brought in where it is (they are the user's library now).
    public static object? EditWatched(WatchedReq r)
    {
        if (Norm(r.Path) is not { } p) return null;
        if (r.Remove)
        {
            SettingsService.Update(s => s.WatchedFolders = s.WatchedFolders.Where(w => Norm(w.Path) != p).ToList());
            ImportFailures.DropTold(p);
            PendingImports.DropPass(p);
            Broadcast();
            FolderWatch.Reconcile();
            return new { ok = true };
        }
        if (!Directory.Exists(p)) return null;
        SetWatched(p, r.Copy, null);
        FolderWatch.Kick(p, 0); // an edit of a listed folder looks at it again too
        return new { ok = true };
    }

    private static void SetWatched(string p, bool? copy, List<string>? skip)
    {
        SettingsService.Update(s =>
        {
            var w = s.WatchedFolders.FirstOrDefault(x => Norm(x.Path) == p);
            if (w == null) s.WatchedFolders = [.. s.WatchedFolders, w = new WatchedFolder { Path = p, Copy = copy ?? s.CopyFilesInsteadOfSymlinking }];
            else if (copy is bool c) w.Copy = c;
            if (skip != null) { w.Skip = skip; w.Linked = []; }
        });
        Broadcast();
        FolderWatch.Reconcile();
    }

    private static void Broadcast() =>
        EventBus.Broadcast("settings-changed", new Events.SettingsChangedFolders(SettingsService.Load().WatchedFolders));

    // The library's items a user deletes or trashes: no watched folder brings them back (their sources join the Skip of every
    // one they are in, as folders can be watched inside each other).
    // Told by every delete before its first item goes (AppOps.Trash, ClearLibrary), so no pass in between finds one gone and its
    // file unskipped; what it returns is for Remember.
    public static List<Forgotten> Forget(IEnumerable<LibraryItem> items)
    {
        var gone = new List<Forgotten>();
        using (LibraryStore.ReadScope())
            foreach (var i in items)
                if (LibraryStore.GetMeta(i.VideoPath) is { } m && FolderScanner.SourceOf(m) is { } src && (m.WatchedFrom != null || BackAgain(m, src)))
                    gone.Add(new(i.VideoPath, src, ApiSecurity.RealPath(src) ?? src, []));
        if (gone.Count == 0) return gone;
        SettingsService.Update(s =>
        {
            foreach (var w in s.WatchedFolders)
            {
                if (Norm(w.Path) is not { } root) continue;
                var skip = LeftOut(w);
                List<string> own = [], linked = [];
                foreach (var g in gone)
                {
                    var p = Under(root, [g.Source]).Count > 0 ? g.Source : g.Real;
                    if (!skip.Add(p)) continue;
                    g.Added.Add((root, p));
                    (Under(root, [p]).Count > 0 ? own : linked).Add(p);
                }
                if (own.Count > 0) w.Skip = [.. w.Skip, .. own];
                if (linked.Count > 0) w.Linked = [.. w.Linked, .. linked];
            }
        });
        Broadcast();
        return gone;
    }
    // an item about to be deleted, its source, that one's real path, and what each watched folder leaves out from this delete on
    public sealed record Forgotten(string VideoPath, string Source, string Real, List<(string Root, string Path)> Added);
    // What a watched folder never imports, as its scan names it or by real path. A folder watched on its own may be linked into
    // another, whose scan then finds its files under other names.
    private static HashSet<string> LeftOut(WatchedFolder w) => [.. w.Skip, .. w.Linked];
    private static bool Has(HashSet<string> left, string path, string? real) => left.Contains(path) || (real != null && left.Contains(real));

    // The delete is over: an item it left in the library is the folder's as before.
    public static void Remember(List<Forgotten> gone)
    {
        List<Forgotten> stay;
        using (LibraryStore.ReadScope()) stay = gone.Where(g => g.Added.Count > 0 && LibraryStore.GetMeta(g.VideoPath) != null).ToList();
        if (stay.Count == 0) return;
        SettingsService.Update(s =>
        {
            foreach (var w in s.WatchedFolders)
            {
                var back = stay.SelectMany(g => g.Added).Where(a => a.Root == Norm(w.Path)).Select(a => a.Path).ToHashSet(StringComparer.Ordinal);
                if (back.Count == 0) continue;
                w.Skip = w.Skip.Where(p => !back.Contains(p)).ToList();
                w.Linked = w.Linked.Where(p => !back.Contains(p)).ToList();
            }
        });
        Broadcast();
    }

    // a let-go copy whose file is back, as far as its size tells, before a pass has read it: deleted now, it stays out as well
    private static bool BackAgain(LibMeta m, string src) => m.SourceSig is { } was && Path.Exists(src)
        && FolderScanner.Identify(src, FolderScanner.Known.Load()) is { } f && SizeOf(f.Sig) == SizeOf(was);

    // One watched folder's pass (Web/FolderWatch.cs): import what's new, import again what changed, and let go of what's gone.
    // Returns true when a file was still being written (its write time younger than `stable`): the caller looks again later.
    //   - new: imported (the folder's link / copy choice), never one in its Skip, never one the library has under another
    //     source (the same Workshop id), never a Steam subscription (FolderScanner: the WE auto-import's alone), never a scene while "Play scenes" is off (the next pass takes it once it's on).
    //   - changed (its Sig): imported again in the form it has; a video's loudness is measured again.
    //   - no bytes: neither, until it has some.
    //   - gone: only an item this folder brought in (LibMeta.WatchedFrom). A link leaves the library (unlinked: AppOps.Trash
    //     without an undo, so the playlist and a playing wallpaper follow, like a delete); a copy stays as the user's own and
    //     is no longer the folder's, until the same file is back at its path, whatever its date (another one there is an item of its own).
    //     Nothing is let go while the folder is missing or reads as empty (an unmounted drive's mount point), or when the source sits under a folder the scan couldn't read. The user's files are never touched.
    //   - away: a missing file whose own drive isn't mounted (Mounts.Deleted: one mounted on a sub-folder, or reached by a link).
    //     Its item stays as it is until the drive is back and tells; a rotation passes it by meanwhile.
    //   - its drive back under another mount name: the same items, at their new paths (FollowDrivesAsync).
    //   - couldn't come in, new or changed: told once per state of the file, and one that can't as it is isn't tried again until
    //     it changes (ImportFailures). A file taken away while the pass ran is no failure.
    //   - the backend died on it three times, importing it or looking into it: told as failed, left alone until it changes, and
    //     the rest comes in (PendingImports). The app closing ends the pass where it is; the next start's goes on.
    // Guard: scripts/test-folder-import.sh § watch, § drive, § failed, § cut off
    public static async Task<bool> WatchPassAsync(string root, TimeSpan stable)
    {
        // a file back at a let-go copy's path with only another date is read against the copy to tell whether it is the same
        // one. Between two passes, never under the gate: gigabytes may be read, and a user's import would wait for them.
        var compared = new Dictionary<(string Path, string Key, string Sig), bool?>();
        while (true)
        {
            var ask = new List<(FolderScanner.Found File, string Key)>();
            bool unsettled;
            await _gate.WaitAsync();
            try { unsettled = await WatchPassLockedAsync(root, stable, compared, ask); }
            finally { _gate.Release(); }
            if (ask.Count == 0) return unsettled;
            foreach (var (f, key) in ask)
            {
                compared[(f.Path, key, f.Sig)] = await Task.Run(() => ImportService.SameAsCopy(f, key, () => PendingImports.Stopping));
                if (PendingImports.Stopping) return false;
            }
        }
    }

    // `compared`: what reading a file against a let-go copy told (null: couldn't be read, asked again at the next pass);
    // `ask` takes the ones still to compare.
    private static async Task<bool> WatchPassLockedAsync(string root, TimeSpan stable, Dictionary<(string Path, string Key, string Sig), bool?> compared,
        List<(FolderScanner.Found File, string Key)> ask)
    {
        var s = SettingsService.Load();
        var w = s.WatchedFolders.FirstOrDefault(x => Norm(x.Path) == root);
        if (w == null) return false;
        if (!Directory.Exists(root))
        {
            Console.WriteLine($"watch: {root}: not there (offline?), nothing changes");
            if (NoteAway(root, LibraryStore.LoadIndex(LibraryStore.Imported).Where(e => e.Value.WatchedFrom == root).Select(e => e.Key)))
                EventBus.Broadcast("library-synced", new Events.LibrarySynced(0));
            return false;
        }
        var known = FolderScanner.Known.Load();
        var pass = PendingImports.Pass(root);
        pass.LookedInVain.Clear();
        var scan = FolderScanner.Scan(root, known, pass);
        if (PendingImports.Stopping) return false;
        var mounts = Mounts.Now();
        if (await FollowDrivesAsync(root, scan, mounts))
        {
            EventBus.Broadcast("library-synced", new Events.LibrarySynced(0));
            known = FolderScanner.Known.Load();   // the old paths are free: another drive's files there are new ones
            pass.LookedInVain.Clear();
            scan = FolderScanner.Scan(root, known, pass);
            if (PendingImports.Stopping) return false;
            mounts = Mounts.Now();
            w = SettingsService.Load().WatchedFolders.FirstOrDefault(x => Norm(x.Path) == root);
            if (w == null) return false;
        }
        var idx = LibraryStore.Held(LibraryStore.Imported);
        var bySrc = new Dictionary<string, (string Key, LibMeta Meta)>(StringComparer.Ordinal);
        foreach (var (k, m) in idx) if (FolderScanner.SourceOf(m) is { } src) bySrc.TryAdd(src, (k, m));
        var skip = LeftOut(w);
        var cutoff = DateTime.UtcNow - stable;
        bool unsettled = false;
        var fresh = new List<FolderScanner.Found>();
        var again = new List<FolderScanner.Found>();
        var adopt = new List<(string Key, string Sig)>();
        var apart = new List<string>();
        foreach (var f in scan.Items)
        {
            // no bytes yet (a browser's placeholder under the final name while it downloads): as one still being written. An
            // old one is no reason to look again soon: its bytes make an event, or the periodic pass finds them.
            if (f.Sig.StartsWith("0:", StringComparison.Ordinal)) { unsettled |= f.Mtime > cutoff; continue; }
            if (bySrc.TryGetValue(f.Path, out var have))
            {
                if (have.Meta.WatchedFrom == null && Other(have.Meta, f))
                {
                    // (InLibrary only says that this path has an item, the copy's own)
                    if (f.Subscription || (f.WorkshopId != null && known.WorkshopIds.Contains(f.WorkshopId))
                        || (f.Kind == "scene" && !s.AllowScenes) || ImportFailures.Hopeless(f.Path, f.Sig)) continue;
                    if (f.Mtime > cutoff) { unsettled = true; continue; }
                    if (SizeOf(have.Meta.SourceSig!) == SizeOf(f.Sig))
                    {
                        if (!compared.TryGetValue((f.Path, have.Key, f.Sig), out var same)) { ask.Add((f, have.Key)); continue; }
                        if (same == true) adopt.Add((have.Key, f.Sig));
                        if (same != false) continue;
                    }
                    apart.Add(have.Key);
                    fresh.Add(f);
                    continue;
                }
                if (have.Meta.WatchedFrom != root) { if (have.Meta.WatchedFrom == null) adopt.Add((have.Key, f.Sig)); continue; }
                if (ImportFailures.Hopeless(f.Path, f.Sig)) continue;
                // in, but the last run stopped before its card picture was made: imported once more, as one of the new
                if (have.Meta.SourceSig == f.Sig) { if (pass.WasCut(f.Path, f.Sig)) fresh.Add(f); continue; }
                if (f.Mtime > cutoff) { unsettled = true; continue; }
                again.Add(f);
                continue;
            }
            if (Has(skip, f.Path, f.Real) || f.InLibrary || f.Subscription || (f.Kind == "scene" && !s.AllowScenes)
                || ImportFailures.Hopeless(f.Path, f.Sig)) continue;
            if (f.Mtime > cutoff) { unsettled = true; continue; }
            fresh.Add(f);
        }
        bool changed = false;
        var failed = pass.LookedInVain.ToList();
        // an item imported once from inside this folder becomes the folder's (its Sig as it is now: nothing is redone)
        if (adopt.Count > 0)
        {
            LibraryStore.UpdateIndex(LibraryStore.Imported, i =>
            {
                foreach (var (k, sig) in adopt) if (i.TryGetValue(k, out var m) && m.WatchedFrom == null) { m.WatchedFrom = root; m.SourceSig = sig; }
                return true;
            });
        }
        // the drive each file is on and where on it, as it is now (its files may have moved to another)
        var moved = new List<(string Key, Mounts.Mount? On)>();
        foreach (var f in scan.Items)
            if (bySrc.TryGetValue(f.Path, out var it) && (it.Meta.WatchedFrom == root || adopt.Any(a => a.Key == it.Key))
                && mounts.Of(f.Real ?? f.Path) is var on && (on?.At != it.Meta.DriveAt || on?.Id != it.Meta.DriveId || on?.Place != it.Meta.DrivePlace)
                && Mounts.TryOf(f.Path, out on)) moved.Add((it.Key, on));
        if (moved.Count > 0)
            LibraryStore.UpdateIndex(LibraryStore.Imported, i =>
            {
                foreach (var (k, on) in moved) if (i.TryGetValue(k, out var m) && m.WatchedFrom == root) { m.DriveAt = on?.At; m.DriveId = on?.Id; m.DrivePlace = on?.Place; }
                return true;
            });
        // a copy let go keeps no source once another file is at its path: an import finds its item by the source, and would
        // write the new file over the user's copy
        if (apart.Count > 0)
        {
            LibraryStore.UpdateIndex(LibraryStore.Imported, i =>
            {
                foreach (var k in apart) if (i.TryGetValue(k, out var m) && m.WatchedFrom == null) { m.SourceUrl = null; m.SourceSig = null; }
                return true;
            }, out bool written);
            if (!written) throw new IOException("the library's index couldn't be written");
        }
        // what the last run's pass landed before it was cut off still joins the playlist
        if (fresh.Count > 0 || pass.LandedBefore.Count > 0)
        {
            if (fresh.Count > 0) Console.WriteLine($"watch: {root}: {fresh.Count} new");
            Interlocked.Add(ref _queued, fresh.Count);
            // a preset's base from this folder, unless the user deleted it here (its Skip)
            string? BaseIn(string id) => scan.WeFolders.TryGetValue(id, out var d) && !Has(skip, d, ApiSecurity.RealPath(d)) && !known.InSteam(d) ? d : null;
            try { await ImportAsync(ToTry(fresh, pass, failed), link: !w.Copy, _ => root, "watch", BaseIn, failed, pass, cutoff); }
            finally { EndIfIdle(); }
            if (PendingImports.Stopping) return false;
        }
        foreach (var f in again)
        {
            if (pass.GivenUp(f.Path, f.Sig)) { failed.Add(ImportFailures.Stopped(f.Path, f.Sig)); continue; }
            if (!pass.Try(f.Path, f.Sig)) return false;
            Console.WriteLine($"watch: {root}: changed: {f.Path}");
            try
            {
                await ImportOneAsync(f, link: !w.Copy, root, pass);
                pass.Had(f.Path);   // in the library before: it joins no playlist again
                changed = true;
            }
            catch (Exception e) when (PendingImports.Stopping) { Console.WriteLine($"watch: {f.Path}: {e.Message}"); return false; }
            catch (Exception e) { Console.WriteLine($"watch: {f.Path}: {e.Message}"); failed.Add(ImportFailures.Of(f, e)); pass.Failed(f.Path); }
        }
        ImportFailures.Report(failed.Where(x => Path.Exists(x.Path)).ToList(), asked: false);
        if (scan.Items.Count + scan.Skipped.Count + scan.Unsupported + failed.Count > 0)   // else maybe an unmounted drive's mount point
        {
            ImportFailures.DropGone(root);
            pass.Drop();   // every file had its turn or is told
        }
        if (again.Count > 0) { LibraryFactsOps.Kick("watch"); PreviewBackfill.Kick("watch"); LibraryService.KickLoudnessForFiles(); }
        // gone
        var present = scan.Items.Select(f => f.Path).ToHashSet(StringComparer.Ordinal);
        var mine = bySrc.Where(kv => kv.Value.Meta.WatchedFrom == root && !present.Contains(kv.Key)).ToList();
        var away = new HashSet<string>(StringComparer.Ordinal);
        if (mine.Count > 0 && scan.Items.Count == 0)
        {
            Console.WriteLine($"watch: {root}: reads as empty, keeps its {mine.Count} item(s) (an unmounted drive?)");
            away.UnionWith(mine.Select(kv => kv.Value.Key));
        }
        else if (mine.Count > 0)
        {
            var links = new List<LibraryItem>();
            var released = new List<string>();
            var bar = PlaylistService.LoadCurrentState()?.VideoPaths ?? [];
            // the mounts on both sides of the look at each file: a drive that comes or goes meanwhile deletes nothing
            mounts = Mounts.Now();
            var missing = mine.Where(kv => !File.Exists(kv.Key) && !Directory.Exists(kv.Key)).ToList();   // (there, but no longer an item: a Skip, a type)
            var then = missing.Count > 0 ? Mounts.Now() : mounts;
            foreach (var (src, (key, meta)) in missing)
            {
                if (!mounts.Deleted(src, meta.DriveAt, meta.DriveId, root) || !then.Deleted(src, meta.DriveAt, meta.DriveId, root)) { away.Add(key); continue; }
                if (scan.Unreadable.Any(u => src.StartsWith(u + "/", StringComparison.Ordinal))) continue;
                var itemDir = Path.Combine(LibraryStore.SourceDir(LibraryStore.Imported), key);
                if (LinkedMedia(itemDir, key, meta, bar) is { } media) links.Add(new LibraryItem { Title = meta.Title ?? key, VideoPath = media, IsScene = meta.IsScene });
                else released.Add(key);
            }
            if (released.Count > 0)
                LibraryStore.UpdateIndex(LibraryStore.Imported, i =>
                {
                    foreach (var k in released) if (i.TryGetValue(k, out var m)) m.WatchedFrom = null;   // its SourceSig stays: Other
                    return true;
                });
            var stayed = new List<LibraryItem>(); // a copy has its place since: the next pass lets it go as one
            if (links.Count > 0) AppOps.Trash(links, undoable: false, failed: stayed, sourceGone: true);
            int left = links.Count - stayed.Count;
            if (left + released.Count > 0)
            {
                Console.WriteLine($"watch: {root}: gone: {left} link(s) left the library, {released.Count} copy(ies) kept");
                changed = true;
            }
        }
        changed |= NoteAway(root, away);
        if (changed) EventBus.Broadcast("library-synced", new Events.LibrarySynced(0));
        return unsettled;
    }

    // A drive that was away and is back in this folder under another mount name (its old one was taken): its items follow it,
    // found by the drive and their place on it, each in the form it has. What changed on the drive meanwhile is the pass's to
    // tell, as if it had its old name: so one with no file there any more gets its new path too, and leaves as a deleted one.
    // Only a drive that surely is the same one: its id is a UUID, it isn't mounted at its old place as well, and a file as
    // large as the library's is at the same place on it (a clone or a second drive with the same id may hold others). Any other
    // drive's files are new ones, and the items wait. What the user deleted from it stays left out, under its new path.
    // → whether anything moved. Guard: scripts/test-folder-import.sh § drive: back under another mount name
    private static async Task<bool> FollowDrivesAsync(string root, FolderScanner.Result scan, Mounts mounts)
    {
        static string At(string dir, string place) => place == "" ? dir : dir + "/" + place;
        // the drive's own folder as this path names it; null: a link further in leads there
        static string? DirOf(string path, string place) =>
            place == "" ? path : path.EndsWith("/" + place, StringComparison.Ordinal) ? path[..^(place.Length + 1)] : null;
        static string? Moved(string path, string from, string to) =>
            path == from ? to : path.StartsWith(from + "/", StringComparison.Ordinal) ? to + path[from.Length..] : null;

        var idx = LibraryStore.LoadIndex(LibraryStore.Imported);
        var waiting = idx.Where(e => e.Value is { WatchedFrom: not null, DriveAt: not null, DriveId: not null, DrivePlace: not null, SourceSig: not null }
                && FolderScanner.SourceOf(e.Value) != null)
            .GroupBy(e => (At: e.Value.DriveAt!, Id: e.Value.DriveId!)).Where(g => !mounts.Has(g.Key.At, g.Key.Id)).ToList();
        if (waiting.Count == 0) return false;
        var found = scan.Items.Where(f => !f.Subscription).Select(f => (File: f, On: mounts.Of(f.Real ?? f.Path)))
            .Where(x => x.On is { Known: true }).ToList();
        var moves = new List<ImportService.Move>();
        var dirs = new List<(string From, string To)>();
        foreach (var g in waiting)
            foreach (var there in found.Where(x => x.On!.Id == g.Key.Id).GroupBy(x => x.On!.At))
            {
                var byPlace = new Dictionary<string, (FolderScanner.Found File, Mounts.Mount On)>(StringComparer.Ordinal);
                foreach (var (f, on) in there) byPlace.TryAdd(on!.Place, (f, on));
                if (!g.Any(e => byPlace.TryGetValue(e.Value.DrivePlace!, out var x) && SizeOf(x.File.Sig) == SizeOf(e.Value.SourceSig!))) continue;
                var dir = byPlace.Select(x => DirOf(x.Value.File.Path, x.Key)).FirstOrDefault(d => d != null && ApiSecurity.RealPath(d) == there.Key);
                // one file may have been two items, one of them through a link: the drive's own path goes first
                foreach (var (key, m) in g.OrderBy(e => DirOf(FolderScanner.SourceOf(e.Value)!, e.Value.DrivePlace!) == null))
                {
                    string src = FolderScanner.SourceOf(m)!, place = m.DrivePlace!;
                    var was = DirOf(src, place);
                    if (byPlace.Remove(place, out var x)) moves.Add(new(key, src, x.File.Path, root, x.On));
                    else if (dir != null && was != null && m.WatchedFrom == root) moves.Add(new(key, src, At(dir, place), root, new(there.Key, g.Key.Id, place, true)));
                    if (dir != null && was != null && !dirs.Contains((was, dir))) dirs.Add((was, dir));
                }
                if (!dirs.Contains((g.Key.At, there.Key))) dirs.Add((g.Key.At, there.Key));
                break;
            }
        // one source, one item: a path that another item has, and keeps, stays that one's (an entry alone is no item:
        // LibraryStore.Held; it follows too, for its settings, after those that are there)
        var items = LibraryStore.Held(LibraryStore.Imported).Select(e => e.Key).ToHashSet(StringComparer.Ordinal);
        moves = moves.OrderBy(v => !items.Contains(v.Key)).ToList();
        for (int n = -1; n != moves.Count;)
        {
            n = moves.Count;
            var from = moves.Select(v => v.Key).ToHashSet(StringComparer.Ordinal);
            var taken = idx.Where(e => items.Contains(e.Key) && !from.Contains(e.Key)).Select(e => FolderScanner.SourceOf(e.Value)).OfType<string>().ToHashSet(StringComparer.Ordinal);
            moves = moves.Where(v => taken.Add(v.To)).ToList();
        }
        // the mounts again, after the look at the files: one that came or went meanwhile is the next pass's
        var then = Mounts.Now();
        moves = moves.Where(v => then.Has(v.On.At, v.On.Id) && idx[v.Key] is var m && !then.Has(m.DriveAt!, m.DriveId!)).ToList();
        if (moves.Count == 0) return false;
        // before the items: cut off in between, none the user deleted comes back
        // (the old path stays left out as well: it may have been another drive's that had the name)
        List<string> Also(List<string> left) => [.. left, .. left.SelectMany(p => dirs.Select(d => Moved(p, d.From, d.To))).OfType<string>().Distinct()
            .Where(p => !left.Contains(p) && Path.Exists(p))];
        bool left = false;
        SettingsService.Update(s =>
        {
            foreach (var x in s.WatchedFolders)
            {
                if (Norm(x.Path) != root) continue;
                List<string> skip = Also(x.Skip), linked = Also(x.Linked);
                left = skip.Count + linked.Count > x.Skip.Count + x.Linked.Count;
                x.Skip = skip; x.Linked = linked;
            }
        });
        if (left) Broadcast();
        await ImportService.FollowAsync(moves);
        foreach (var d in moves.Select(v => (From: idx[v.Key].DriveAt, To: v.On.At)).Distinct())
            Console.WriteLine($"watch: {root}: a drive is back under another name, its items follow: {d.From} -> {d.To}");
        return true;
    }

    // The items of each watched folder whose files were away at its last pass. → whether others are now: the pages read the
    // library again. A rotation's skip flags follow (LiascapePlayerProgram.BuildItems), at the first pass too: the player may
    // hold what an earlier run told it.
    private static readonly Dictionary<string, HashSet<string>> _away = new(StringComparer.Ordinal);
    private static bool NoteAway(string root, IEnumerable<string> keys)
    {
        var now = keys.ToHashSet(StringComparer.Ordinal);
        bool first = !_away.TryGetValue(root, out var was), other = !now.SetEquals(was ?? []);
        if (!first && !other) return false;
        _away[root] = now;
        if (other) Console.WriteLine($"watch: {root}: {now.Count} item(s) kept while their files are away");
        Liascape.Player.LiascapePlayerProgram.PushItems();
        return other;
    }

    // The files at this let-go copy's path aren't in the state it was made from (its SourceSig): another wallpaper, or the same
    // one with new dates (a sync, a restored backup), which only their content tells (ImportService.SameAsCopy). The same
    // Workshop id is the same wallpaper whatever its files are.
    private static bool Other(LibMeta copy, FolderScanner.Found f) =>
        copy.SourceSig != null && copy.SourceSig != f.Sig && (f.WorkshopId == null || copy.WorkshopId != f.WorkshopId);

    // the size a state (FolderScanner.Found.Sig) holds
    private static string SizeOf(string sig) => sig[..sig.IndexOf(':')];

    // a pass's new items, each as its turn comes: one the backend died on three times is told instead
    private static IEnumerable<FolderScanner.Found> ToTry(List<FolderScanner.Found> fresh, PendingImports.Batch pass, List<ImportFailures.Failure> failed)
    {
        foreach (var f in fresh)
        {
            if (pass.GivenUp(f.Path, f.Sig)) { failed.Add(ImportFailures.Stopped(f.Path, f.Sig)); Step(1); continue; }
            if (!pass.Try(f.Path, f.Sig)) yield break;
            yield return f;
        }
    }

    // The play path of an imported item that only links to its source (the item folder is a link to a Wallpaper Engine folder,
    // or its media file is a link), as the library and the playlist name it; null = the library's own copy. Its source is gone,
    // so the media can't be read: a scene is its folder, a video the playlist's path under the folder, else the link itself.
    private static string? LinkedMedia(string itemDir, string key, LibMeta meta, List<string> bar)
    {
        bool linkDir = LibraryService.IsSymlink(itemDir);
        string? linkFile = null;
        if (!linkDir)
        {
            linkFile = LibraryService.LinkedFile(itemDir, key);
            if (linkFile == null) return null;
        }
        if (meta.IsScene) return itemDir;
        return bar.FirstOrDefault(p => p.StartsWith(itemDir + "/", StringComparison.Ordinal)) ?? linkFile ?? Path.Combine(itemDir, key);
    }
}
