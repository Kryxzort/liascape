using System;
using System.Collections.Generic;
using System.IO;
using System.Linq;
using System.Text.Json;

namespace Liascape.Helpers;

// The files a user picks for a scene's picture slots (a `scenetexture` property, e.g. "Custom 1:1 Image / GIF"), kept as
// Liascape's own copies: `scene-files/<pick id>/<the file's own name>` in the data dir. A copy because the sidebar's preview
// (/media, /still) serves only under the data dir, the item keeps its picture when the original is moved or deleted, and
// the path the core reads is a file Liascape made and checked. The name keeps its extension: the core picks its decoder
// by it (RenderContext.cpp `imageFileFormat`, `isVideoFile`). A copy goes with the save that takes it out of its item's
// entry (`Release`), never because no index names it. .claude/rules/backend/library.md § Scene properties.
public static class SceneFiles
{
    // what a pick may be: what the core loads into a slot AND the header check (`ApiSecurity.HeadIsMedia`) can tell apart —
    // the core's .bmp / .tga have no such header, a WebP no decoder in the core
    public static readonly string[] PictureExtensions = ["png", "jpg", "jpeg", "gif"];
    public static readonly string[] VideoExtensions = ["mp4", "m4v", "webm", "mkv", "mov"];
    // the core's own cap on an image file (RenderContext.cpp `imageFileTexture`); a video streams from the file, so its cap
    // is the link import's (LinkImport.MaxBytes)
    public const long MaxPictureBytes = 64L << 20;
    public const long MaxVideoBytes = 4L * 1000 * 1000 * 1000;

    // a pick's copy and the save of its override, or a release: one at a time, so a release never reads the indexes between
    // the two
    public static readonly object Gate = new();

    internal static string? TestRoot; // player-selftest's own folder: never the user's data dir
    internal static Action<string>? BeforeCopy; // player-selftest: the source changing between Take's checks and its copy
    public static string Root => TestRoot ?? Path.Combine(AppDirs.Data, "scene-files");

    public static bool IsVideo(string path) => VideoExtensions.Contains(Ext(path));
    private static string Ext(string path) => Path.GetExtension(path).TrimStart('.').ToLowerInvariant();

    // A picked file in the store: an absolute path without `..`, exactly `<root>/<pick id>/<name>`, whose real path (links
    // resolved) is that same kind of file inside the store's real folder and a regular file. What `Coerce` takes for a
    // scenetexture, so a saved override can only ever name a copy Liascape made.
    // Guard: player-selftest SceneFileAssertions
    public static bool IsStored(string? path)
    {
        if (string.IsNullOrEmpty(path) || path[0] != '/' || path.Contains('\0') || path.Split('/').Contains("..")) return false;
        string root = Root.TrimEnd('/') + "/";
        if (!path.StartsWith(root, StringComparison.Ordinal)) return false;
        var rest = path[root.Length..].Split('/');
        if (rest.Length != 2 || rest[0].Length == 0 || rest[1].Length == 0 || rest[1][0] == '.') return false;
        if (!PictureExtensions.Contains(Ext(path)) && !VideoExtensions.Contains(Ext(path))) return false;
        if (Web.ApiSecurity.RealPath(Root) is not { } realRoot || Web.ApiSecurity.RealPath(path) is not { } real
            || real != realRoot.TrimEnd('/') + "/" + string.Join('/', rest)) return false;
        return Web.ApiSecurity.ReadHead(real, 1) != null; // a regular file (a FIFO or a directory reads as null)
    }

    // The user's picked file → its copy in the store, or why it can't go in a scene's slot (the row shows the reason). Only
    // a picture (PNG, JPEG, GIF: an animated GIF plays) or, where the scene takes one (`general.supportsvideo`, as Wallpaper
    // Engine's own picker), a video; its first bytes that family's; a regular file within the core's size cap. Copied
    // through a temporary name in its new pick folder, so a half-copied file is never a stored one, and the copy checked
    // again (its size and first bytes): the file may change between the checks and the copy.
    // Guard: player-selftest SceneFileAssertions, scripts/test-presets.sh § 2 picked files
    public static (string? Path, string? Error) Take(string? source, bool takesVideo)
    {
        if (string.IsNullOrEmpty(source) || source[0] != '/' || source.Contains('\0')) return (null, "not a file's full path");
        string ext = Ext(source);
        bool video = VideoExtensions.Contains(ext);
        string kinds = "a PNG, JPEG or GIF picture" + (takesVideo ? ", or an MP4, M4V, WebM, MKV or MOV video" : "");
        if (!video && !PictureExtensions.Contains(ext))
            return (null, ext == "" ? $"a file without a type: pick {kinds}" : $"{ext.ToUpperInvariant()} files don't load in a scene: pick {kinds}");
        if (video && !takesVideo) return (null, "this scene takes a picture here, not a video");
        var head = Web.ApiSecurity.ReadHead(source, 16);
        if (head == null) return (null, File.Exists(source) || Directory.Exists(source) ? "not a regular file" : "the file isn't there");
        if (!Web.ApiSecurity.HeadIsMedia(source, picture: !video))
            return (null, video ? $"not a video: its contents aren't a video file's" : $"not a picture: its contents aren't a PNG, JPEG or GIF");
        string? TooBig(long n) => !video && n > MaxPictureBytes ? "over 64 MiB: too big for a scene's picture"
            : video && n > MaxVideoBytes ? "over 4 GB: too big for a scene's video" : null;
        long size;
        try { size = new FileInfo(source).Length; } catch { return (null, "the file can't be read"); }
        if (TooBig(size) is { } big) return (null, big);

        string dir = Path.Combine(Root, Guid.NewGuid().ToString("N")[..12]);
        string name = SafeName(Path.GetFileName(source), ext);
        string to = Path.Combine(dir, name), part = Path.Combine(dir, ".part." + ext); // never longer than `name`, which may be as long as a file's can be
        string? why;
        try
        {
            Directory.CreateDirectory(dir);
            BeforeCopy?.Invoke(source);
            File.Copy(source, part);
            why = TooBig(new FileInfo(part).Length)
                ?? (Web.ApiSecurity.HeadIsMedia(part, picture: !video) ? null : "couldn't copy it into Liascape's folder: it changed while it was copied");
            if (why == null) { File.Move(part, to); return (to, null); }
        }
        catch (Exception e) { why = $"couldn't copy it into Liascape's folder: {e.Message}"; }
        try { Directory.Delete(dir, recursive: true); } catch { }
        return (null, why);
    }

    // the file's own name where it can be one here: no control characters, no leading dot, at most 120 characters (the
    // extension kept, the core decides by it)
    private static string SafeName(string name, string ext)
    {
        bool ok = name.Length is > 0 and <= 120 && name[0] != '.' && !name.Any(char.IsControl) && !name.Contains('/');
        return ok ? name : "picked." + ext;
    }

    // Deletes the copies among `taken`, the values a change by the user took out of an item's entry (its slot picked again or
    // reset, "Reset all", "Clear library"), once that change is written: only those, and none that an index (its entries kept
    // as they are too, and an index set aside because it wasn't JSON) or a trashed item's saved entry (its Undo brings it back)
    // still names; nothing while a trash or an Undo runs, or while one of those can't be read (`Referenced`). A copy nobody
    // took out stays, however unused it looks: a library, or one source of it, on a drive that isn't mounted reads as empty,
    // and the copy may be the user's only one. So one that a crash left between its copy and its save stays for good, and so
    // does the pick of an entry that leaves its index another way. Guard: scripts/test-presets.sh § 2 picked files,
    // player-selftest SceneFileAssertions
    public static int Release(IEnumerable<string> taken)
    {
        lock (Gate) return Release(taken, () => Referenced(() => LibraryService.Moves, InIndexes, InTrash));
    }

    internal static int Release(IEnumerable<string> taken, Func<HashSet<string>?> named)
    {
        // IsStored: a folder of the store itself (`Take`), never one behind a link
        var dirs = taken.Where(IsStored).Select(p => Path.GetDirectoryName(p)!).Distinct().ToList();
        if (dirs.Count == 0 || named() is not { } keep) return 0;
        int n = 0;
        foreach (var dir in dirs.Where(d => !keep.Any(k => k.StartsWith(d + "/", StringComparison.Ordinal))))
            try { Directory.Delete(dir, recursive: true); n++; } catch { }
        return n;
    }

    // the copies an item's entry names, in its own values and each screen's; with a `name` or a `place` only that slot's, only
    // that screen's: what a save of them can take out (LibraryService.SaveSceneProp)
    public static HashSet<string> Named(LibMeta? m, string? name = null, string? place = null)
    {
        var picks = new HashSet<string>(StringComparer.Ordinal);
        void Add(Dictionary<string, JsonElement>? props)
        {
            if (props != null) foreach (var (n, v) in props) if (name == null || n == name) Strings(v, Root.TrimEnd('/') + "/", picks);
        }
        if (place == null) Add(m?.SceneProps);
        if (m?.Screens is { } screens) foreach (var (p, v) in screens) if (place == null || p == place) Add(v.SceneProps);
        return picks;
    }

    // The picks the library names, or null when a trash or an Undo (`LibraryService.Moves`) ran during the reads:
    // `Release` then deletes nothing. A trash or its Undo moves an item's override between the indexes and the trash in two
    // steps (`LibraryService.Trash`: the trash's saved entry written, then, its folder moved, the index entry dropped;
    // `RestoreBatch`: the index entry back, then its saved entry deleted), so it is in one of them at every moment, but one
    // read of each can miss it when a move lands between the two. Read the indexes, the trash, then the indexes again
    // and a single move is seen (a trash by the first two reads, an Undo by the last two), even one the counts don't
    // see; several moves can hide it from every read, and the counts catch those. A read that fails (an index, a saved
    // entry or the trash's folders) may have missed any pick: null too.
    // Guard: player-selftest SceneFileAssertions (a trash or an Undo after each read; an Undo and a trash again; a read that
    // fails), scripts/test-presets.sh § 2 picked files (an unreadable saved entry, index and index folder)
    internal static HashSet<string>? Referenced(Func<(long Started, long Done)> moves, Func<IEnumerable<string>> indexes,
        Func<IEnumerable<string>> trash)
    {
        var before = moves();
        if (before.Started != before.Done) return null;
        HashSet<string> keep;
        try
        {
            keep = new HashSet<string>(indexes(), StringComparer.Ordinal);
            keep.UnionWith(trash());
            keep.UnionWith(indexes());
        }
        catch { return null; }
        return moves().Started == before.Started ? keep : null;
    }

    private static List<string> InIndexes()
    {
        string prefix = Root.TrimEnd('/') + "/";
        var keep = new HashSet<string>(StringComparer.Ordinal);
        foreach (var source in LibraryStore.Sources)
        {
            var idx = LibraryStore.ReadIndex(source);
            foreach (var meta in idx.Values) keep.UnionWith(Named(meta));
            // an entry kept as it is (LibraryStore.ReadIndex) still names its picks: read back by a later build, it needs them
            if (idx is LibIndex li)
                foreach (var u in li.Unread.Values)
                {
                    using var doc = JsonDocument.Parse(u.Raw);
                    Strings(doc.RootElement, prefix, keep);
                }
        }
        // an index set aside because it wasn't JSON (LibraryStore.LoadForWrite) can't be parsed: a pick whose id appears
        // anywhere in its text is kept, for when the user fixes the file and puts it back (an id is 12 random hex digits:
        // a false match only keeps a folder). Guard: scripts/test-library-facts.sh § 8, § 9
        var aside = LibraryStore.SetAsideIndexPaths().Select(File.ReadAllText).ToList();
        if (aside.Count > 0)
            foreach (var dir in SafeDirs(Root))
                if (aside.Any(t => t.Contains(Path.GetFileName(dir), StringComparison.Ordinal))) keep.Add(dir.TrimEnd('/') + "/");
        return [.. keep];
    }

    private static List<string> InTrash()
    {
        string prefix = Root.TrimEnd('/') + "/";
        var keep = new HashSet<string>(StringComparer.Ordinal);
        foreach (var v in Web.AppOps.UndoSceneProps()) Strings(v, prefix, keep); // "Same everywhere" can be undone
        if (Directory.Exists(LibraryService.TrashPath))
            foreach (var f in SavedEntries(LibraryService.TrashPath))
            {
                using var doc = JsonDocument.Parse(File.ReadAllText(f));
                Strings(doc.RootElement, prefix, keep);
                // a kept entry (one this build can't read) is saved as its JSON text: its picks sit inside that string.
                // Guard: scripts/test-library-facts.sh § 8
                if (doc.RootElement.TryGetProperty("Raw", out var raw) && raw.ValueKind == JsonValueKind.String)
                {
                    using var kept = JsonDocument.Parse(raw.GetString()!);
                    Strings(kept.RootElement, prefix, keep);
                }
            }
        return [.. keep];
    }

    private static void Strings(JsonElement e, string prefix, HashSet<string> into)
    {
        switch (e.ValueKind)
        {
            case JsonValueKind.String when e.GetString() is { } s && s.StartsWith(prefix, StringComparison.Ordinal): into.Add(s); break;
            case JsonValueKind.Object: foreach (var p in e.EnumerateObject()) Strings(p.Value, prefix, into); break;
            case JsonValueKind.Array: foreach (var x in e.EnumerateArray()) Strings(x, prefix, into); break;
        }
    }

    private static IEnumerable<string> SafeDirs(string dir)
    {
        try { return Directory.GetDirectories(dir); } catch { return []; }
    }

    // a trashed item's saved entry: `.trash/<batch>/<source>/<key>.meta.json`
    private static IEnumerable<string> SavedEntries(string trash) =>
        Directory.GetDirectories(trash).SelectMany(Directory.GetDirectories).SelectMany(s => Directory.GetFiles(s, "*.meta.json"));
}
