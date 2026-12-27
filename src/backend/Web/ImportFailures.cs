using System;
using System.Collections.Generic;
using System.IO;
using System.Linq;
using System.Text.Json;
using Liascape.Helpers;

namespace Liascape.Web;

// The imports from this PC that didn't end in the library (FolderImportOps: a dialog's, a watched folder's), each by its
// file's name and a reason in plain words; what ffmpeg or an exception said stays in the log. One is told until a page has
// shown it and the user closed it (POST /library/import-failures/seen): an import runs on after its dialog, its page and even
// the window are gone, so what no page was there to hear waits for the next one, across a restart too, and what one page
// showed no other shows again. It is told no more once its file came in after all, or is gone from its watched folder.
// Pages hear the whole untold list on each change (WS `import-failures`) and read it when they connect (GET
// /library/import-failures).
// A watched folder looks at its files at every pass, so a failure there is remembered with the file's state (Sig) once told:
// the same file is never told twice, and one that can never come in as it is (Final) isn't tried again until it changes.
// Kept in memory and in import-failures.json in the data dir, which only `serve` writes; a save that fails (a full disk is one
// of the failures told) is logged and costs only what a restart would remember.
// Guard: scripts/test-folder-import.sh § failed, --probe probe-import.js import:failed:*
public static class ImportFailures
{
    // Sig: the file's state when it failed (FolderScanner.Found.Sig), null when there was none to read
    public sealed record Failure(string Path, string Name, string Reason, string? Sig, bool Final);

    public sealed class Entry
    {
        public string Name { get; set; } = "";
        public string Reason { get; set; } = "";
        public string? Sig { get; set; }
        public bool Final { get; set; }
        public bool Told { get; set; }
    }

    // the camelCase names are the wire's
    [ApiShape] public sealed record Answer(List<FailedAnswer> failures);
    public sealed record FailedAnswer(string path, string name, string reason);
    [ApiShape] public sealed record SeenReq(List<string>? Paths);

    private static readonly object Gate = new();
    private static string FilePath => Path.Combine(AppDirs.Data, "import-failures.json");
    private static Dictionary<string, Entry>? _all;   // by path; under Gate

    private static Dictionary<string, Entry> All()
    {
        if (_all != null) return _all;
        try { _all = AtomicFile.ReadJson<Dictionary<string, Entry>>(FilePath); }
        catch (Exception e) { Console.WriteLine($"import failures: {FilePath} unreadable ({e.Message}), starting empty"); }
        return _all ??= new();
    }

    public static Answer Untold() { lock (Gate) return new(Rows()); }
    private static List<FailedAnswer> Rows() => All().Where(e => !e.Value.Told)
        .OrderBy(e => e.Key, StringComparer.OrdinalIgnoreCase).Select(e => new FailedAnswer(e.Key, e.Value.Name, e.Value.Reason)).ToList();

    // `edit` returns whether it changed anything: then saved, and sent to the pages when what is untold changed (under Gate, so
    // they hear the changes in their order)
    private static void Change(Func<Dictionary<string, Entry>, bool> edit)
    {
        lock (Gate)
        {
            var was = Rows();
            if (!edit(All())) return;
            try { AtomicFile.WriteAllText(FilePath, JsonSerializer.Serialize(All(), new JsonSerializerOptions { WriteIndented = true })); }
            catch (Exception e) when (e is IOException or UnauthorizedAccessException) { Console.WriteLine($"import failures: not saved: {e.Message}"); }
            var now = Rows();
            if (!now.SequenceEqual(was)) EventBus.Broadcast("import-failures", new Answer(now));
        }
    }

    // One batch's failures, together: the pages show them as one message. `asked`: the user asked for this import (the
    // dialog), so a file told before is told again; a watched folder's is told once per state of the file.
    public static void Report(IReadOnlyCollection<Failure> failed, bool asked)
    {
        if (failed.Count == 0) return;
        Change(all =>
        {
            bool changed = false;
            foreach (var f in failed)
            {
                bool told = false;
                if (!asked && all.TryGetValue(f.Path, out var had) && had.Sig == f.Sig)
                {
                    if (had.Reason == f.Reason && had.Final == f.Final) continue;
                    told = had.Told;
                }
                all[f.Path] = new Entry { Name = f.Name, Reason = f.Reason, Sig = f.Sig, Final = f.Final, Told = told };
                changed = true;
            }
            return changed;
        });
    }

    // a file in this state can't come in: a watched folder's pass leaves it alone
    public static bool Hopeless(string path, string sig)
    {
        lock (Gate) return All().TryGetValue(path, out var e) && e.Final && e.Sig == sig;
    }

    public static void CameIn(string path) => Change(all => all.Remove(path));

    // A page showed these and the user closed them. One under a watched folder stays, told, for the folder's later passes.
    public static void Seen(IEnumerable<string> paths)
    {
        var watched = SettingsService.Load().WatchedFolders.Select(w => FolderImportOps.Norm(w.Path)).OfType<string>().ToList();
        Change(all =>
        {
            bool changed = false;
            foreach (var p in paths)
            {
                if (!all.TryGetValue(p, out var e) || e.Told) continue;
                if (e.Sig != null && watched.Any(w => Under(w, p))) e.Told = true; else all.Remove(p);
                changed = true;
            }
            return changed;
        });
    }

    // a watched folder's files that are gone from it
    public static void DropGone(string root) =>
        Change(all => RemoveWhere(all, (p, e) => e.Sig != null && Under(root, p) && !Path.Exists(p)));

    // the folder is no longer watched: added again, it tells its failures again
    public static void DropTold(string root) => Change(all => RemoveWhere(all, (p, e) => e.Told && Under(root, p)));

    private static bool RemoveWhere(Dictionary<string, Entry> all, Func<string, Entry, bool> which)
    {
        var gone = all.Where(e => which(e.Key, e.Value)).Select(e => e.Key).ToList();
        foreach (var p in gone) all.Remove(p);
        return gone.Count > 0;
    }

    private static bool Under(string root, string path) => path.StartsWith(root.TrimEnd('/') + "/", StringComparison.Ordinal);

    // ---- why, in plain words ----

    // `e`: what importing `f` threw
    public static Failure Of(FolderScanner.Found f, Exception e)
    {
        const int NoSpace = 28, OverQuota = 122;   // ENOSPC, EDQUOT: .NET keeps the errno in HResult
        string reason = e is ImportRefused r ? r.Reason
            : !Path.Exists(f.Path) ? Gone
            : e is IOException { HResult: NoSpace or OverQuota } ? "There isn't enough room on the library's disk"
            : e is UnauthorizedAccessException ? "Liascape isn't allowed to read it, or to write to its library"
            : Other;
        return new(f.Path, NameOf(f), reason, f.Sig, e is ImportRefused { Final: true });
    }

    // an import that threw nothing and gave no item
    public static Failure Nothing(FolderScanner.Found f) => new(f.Path, NameOf(f), Path.Exists(f.Path) ? Other : Gone, f.Sig, false);

    // a path that was a wallpaper when the dialog listed it and isn't one now
    public static Failure NotFound(string path)
    {
        string reason = !Path.Exists(path) ? Gone
            : (LivelyPackage.IsZipName(path) && File.Exists(path) ? LivelyPackage.ReadZip(path).Reason
                : LivelyPackage.InfoIn(path) != null ? LivelyPackage.ReadFolder(path).Reason : null)
            ?? "It isn't a wallpaper Liascape can play";
        return new(path, Path.GetFileName(path), reason, null, false);
    }

    public static Failure Subscription(FolderScanner.Found f) =>
        new(f.Path, NameOf(f), "It's one of your Steam subscriptions: Import new Workshop wallpapers brings those in", f.Sig, false);

    public static Failure Unknown(string path) => new(path, Path.GetFileName(path), Other, null, false);

    // the backend died each time it imported this one (PendingImports); final, or its watched folder's next pass would import it
    public static Failure Stopped(string path, string? sig) => new(path, Path.GetFileName(path), "Liascape stopped each time it tried to add it", sig, sig != null);

    private const string Gone = "It isn't there any more", Other = "It couldn't be added to the library";

    // a Wallpaper Engine folder is mostly named by its Workshop id, which says nothing: its title
    private static string NameOf(FolderScanner.Found f) => f.Folder ? f.Title : Path.GetFileName(f.Path);
}
