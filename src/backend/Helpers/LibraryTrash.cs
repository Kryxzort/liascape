using System;
using System.Collections.Generic;
using System.IO;
using System.Linq;
using System.Text.Json;
using System.Text.RegularExpressions;
using Liascape.Models;

namespace Liascape.Helpers;

// The deleted wallpapers on disk (`library/.trash/<batch>/<source>/<key>` + `<key>.meta.json`: LibraryService.Trash) as a list,
// and one of them put back, whatever this process still knows of its delete (Settings → Deleted wallpapers; the Undo stack is
// only in memory). A restore never replaces anything: a wallpaper whose name, or whose Workshop item, the library has again
// stays in the trash and says so.
// Nothing here deletes a wallpaper. Guard: scripts/test-trash-view.sh
public static partial class LibraryTrash
{
    // one deleted wallpaper: where it is in the trash
    [Liascape.Web.ApiShape] public sealed record Id(string? Batch, string? Source, string? Key);

    // `DiskBytes`: what it takes in the trash (0 for `Link`: only a link to files elsewhere). `Blocked`: why it can't come back
    // now, null when it can. `Note`: what coming back means when its files aren't here
    [Liascape.Web.ApiShape] public sealed record Row(string Batch, string Source, string Key, string Title, DateTime DeletedAt, bool IsScene,
        string? VideoPath, string? ThumbnailPath, string? AnimatedThumbnailPath, string? FilesVersion, long DiskBytes, bool Link,
        string? Blocked, string? Note);
    // `Playlists`: the deleted saved playlists (TrashedPlaylists)
    [Liascape.Web.ApiShape] public sealed record Listing(List<Row> Items, List<TrashedPlaylists.Row> Playlists);

    // a delete's batch (AppOps.Trash). Everything else in the trash is staging a copy or a download uses (import-…, copy-…,
    // redl-old-…: ImportService.LeftStages) or a deleted saved playlist (pl-…: TrashedPlaylists), never a deleted wallpaper
    [GeneratedRegex(@"^[0-9a-f]{8}\z")] private static partial Regex BatchName();
    private const string RecordSuffix = ".meta.json", PlacesFile = "places.json";

    public static string BatchDir(string batch) => Path.Combine(LibraryService.TrashPath, batch);

    // A request names a batch, a source and a folder, never a path: anything that could leave the trash is no id
    public static bool Valid(Id? id) => id is { Batch: { } b, Source: { } s, Key: { Length: > 0 } k } && BatchName().IsMatch(b)
        && LibraryStore.Sources.Contains(s) && k is not ("." or "..") && !k.Contains('/') && !k.Contains('\0');

    // the source's folder in the batch; null when either is missing or a link, which could lead anywhere
    private static string? SourceDirOf(string batchDir, string source)
    {
        var dir = Path.Combine(batchDir, source);
        return Directory.Exists(dir) && !LibraryService.IsSymlink(batchDir) && !LibraryService.IsSymlink(dir) ? dir : null;
    }

    internal static bool There(string path) => Directory.Exists(path) || File.Exists(path) || LibraryService.IsSymlink(path);

    private static LibraryService.TrashedEntry? Read(string file, string key)
    {
        try { return JsonSerializer.Deserialize<LibraryService.TrashedEntry>(File.ReadAllText(file)) is { } e && e.Key == key ? e : null; }
        catch (Exception x) when (x is JsonException or IOException or UnauthorizedAccessException) { return null; }
    }

    // what it takes in the trash, measured once: nothing changes a deleted wallpaper's files
    private static readonly System.Collections.Concurrent.ConcurrentDictionary<string, long> _bytes = new(StringComparer.Ordinal);
    private static long BytesOf(string dir)
    {
        if (_bytes.TryGetValue(dir, out var known)) return known;
        return Liascape.Web.LibraryFactsOps.BytesUnder(dir) is long b ? _bytes[dir] = b : 0;
    }

    // The newest first. A record an earlier build wrote says no title or time of its own: its index entry's title, and the
    // time the record was written, which is when the wallpaper was deleted. A record with no folder beside it has nothing to
    // bring back (the folder was gone when the item was deleted, or a restore cut short left it: Mend) and isn't listed.
    // `unread`: the last of what couldn't be read.
    private static List<Row> List(out Exception? unread)
    {
        if (CutShort().Count > 0) Mend();
        var rows = new List<Row>();
        var batches = Batches();
        unread = null;
        var build = LibraryService.ItemBuilder();
        var indexes = new Dictionary<string, Dictionary<string, LibMeta>>();
        foreach (var batchDir in batches)
            foreach (var source in LibraryStore.Sources)
            {
                if (SourceDirOf(batchDir, source) is not { } dir) continue;
                string[] records;
                try { records = Directory.GetFiles(dir, "*" + RecordSuffix); }
                catch (DirectoryNotFoundException) { continue; } // restored meanwhile
                catch (Exception e) when (e is IOException or UnauthorizedAccessException) { unread = e; Console.WriteLine($"library: trash: {dir} can't be read: {e.Message}"); continue; }
                foreach (var file in records)
                    try
                    {
                        string key = Path.GetFileName(file)[..^RecordSuffix.Length], folder = Path.Combine(dir, key);
                        bool link = LibraryService.IsSymlink(folder);
                        if (!link && !Directory.Exists(folder)) continue;
                        var e = Read(file, key);
                        if (!indexes.TryGetValue(source, out var idx)) indexes[source] = idx = LibraryStore.LoadIndex(source);
                        var item = build(source, folder, e?.Meta);
                        rows.Add(new Row(Path.GetFileName(batchDir), source, key, e?.Title ?? e?.Meta?.Title ?? key, e?.DeletedAt ?? File.GetLastWriteTimeUtc(file),
                            item?.IsScene ?? e?.IsScene ?? false, item?.VideoPath, item?.ThumbnailPath, item?.AnimatedThumbnailPath, item?.FilesVersion,
                            link ? 0 : BytesOf(folder), link,
                            e == null ? Unreadable : BlockedBy(source, key, e, idx, folder),
                            !link || Directory.Exists(folder) || SteamsNow(source, folder, e?.Meta) != null ? null : SteamRemoved(source, folder, e?.Meta) ? "Steam has removed its files. Bringing it back subscribes to it again."
                                : "The files it links to can't be found now."));
                    }
                    catch (Exception x) when (x is IOException or UnauthorizedAccessException) { Console.WriteLine($"library: trash: {file}: {x.Message}"); }
            }
        return rows.OrderByDescending(r => r.DeletedAt).ThenBy(r => r.Title, StringComparer.OrdinalIgnoreCase).ToList();
    }

    // Everything deleted. It throws when nothing could be listed and something couldn't be read: that is no empty trash.
    public static Listing All()
    {
        var items = List(out var unread);
        var playlists = TrashedPlaylists.List();
        return items.Count + playlists.Count == 0 && unread != null ? throw unread : new(items, playlists);
    }

    // when the wallpaper was deleted (List's `DeletedAt`)
    internal static DateTime DeletedAt(Id id)
    {
        var record = Path.Combine(BatchDir(id.Batch!), id.Source!, id.Key! + RecordSuffix);
        return Read(record, id.Key!)?.DeletedAt ?? File.GetLastWriteTimeUtc(record);
    }

    // every delete's batch; none when there is no trash. Throws when there is one that can't be read.
    private static List<string> Batches() => !There(LibraryService.TrashPath) ? []
        : Directory.GetDirectories(LibraryService.TrashPath).Where(b => BatchName().IsMatch(Path.GetFileName(b))).ToList();

    // every record of a deleted wallpaper in the trash
    private static IEnumerable<(string Batch, string Source, string Key, string File)> Records()
    {
        foreach (var batch in Batches())
            foreach (var source in LibraryStore.Sources)
                if (SourceDirOf(batch, source) is { } dir)
                    foreach (var file in Directory.GetFiles(dir, "*" + RecordSuffix))
                        yield return (batch, source, Path.GetFileName(file)[..^RecordSuffix.Length], file);
    }

    // The records something cut short left, for Mend to end. A restore's or an Undo's: the folder is back in the library (the
    // very one: its inode), its entry may not be in the index yet, and the record says `Returning`. A delete's: the same without
    // that word, its folder still to move; or, at `start` alone (an import replacing a wallpaper's files looks the same for a
    // moment), the folder in the trash and its entry still in the index.
    // Asked without the index lock it is only a hint: a delete under way looks the same between its record and its folder's move.
    private static List<(string Batch, string Source, string Key, string File)> CutShort(bool start = false)
    {
        List<(string, string, string, string)> left = [];
        var indexes = new Dictionary<string, Dictionary<string, LibMeta>>();
        try
        {
            foreach (var (batch, source, key, file) in Records())
            {
                if (LeftBy(source, key, file) != null || LibraryService.IsSymlink(Aside(Path.Combine(Path.GetDirectoryName(file)!, key)))) { left.Add((batch, source, key, file)); continue; }
                if (!start) continue;
                if (!indexes.TryGetValue(source, out var idx)) indexes[source] = idx = LibraryStore.LoadIndex(source);
                if (EntryLeft(source, key, file, idx)) left.Add((batch, source, key, file));
            }
        }
        catch (Exception e) when (e is IOException or UnauthorizedAccessException) { } // a batch that goes meanwhile, or one that can't be read: the next time
        return left;
    }

    // the record, when its folder is in the library and not in the trash, else null. A link in the trash in its place is the one the
    // folder came back for (LibraryService.Swap).
    private static LibraryService.TrashedEntry? LeftBy(string source, string key, string file)
    {
        string from = Path.Combine(Path.GetDirectoryName(file)!, key), to = LibraryStore.ItemDir((source, key));
        bool link = LibraryService.IsSymlink(from);
        if (!There(to) || (link ? LibraryService.IsSymlink(to) : There(from))) return null;
        return Read(file, key) is { Inode: { } inode } e && (!link || e.Returning) && Liascape.Web.LibraryFactsOps.InodeOf(to) == inode ? e : null;
    }

    // where the library's link waits while a trashed folder takes its place, on a file system that can't swap the two
    internal static string Aside(string trashed) => Path.Combine(Path.GetDirectoryName(trashed)!, $".{Path.GetFileName(trashed)}.link");
    // the link a folder came back for, out of the trash: only ever a link, never what it leads to
    internal static void DropLink(string trashed)
    {
        foreach (var at in new[] { trashed, Aside(trashed) })
            if (LibraryService.IsSymlink(at)) try { File.Delete(at); } catch (Exception e) when (e is IOException or UnauthorizedAccessException) { Console.WriteLine($"library: trash: {at}: {e.Message}"); }
    }

    // The same Workshop item's place in the library's other Workshop folder (Steam's in local/, an own download in workshop/)
    internal static (string Source, string Key)? OtherOf(string source, string key) =>
        source == LibraryStore.Local ? (LibraryStore.Workshop, key) : source == LibraryStore.Workshop ? (LibraryStore.Local, key) : null;
    // Whether the library has it there, so that it would be there twice. A link that leads nowhere has nothing: a folder with
    // files comes back, and that link goes after it (DropDeadOther).
    internal static bool InOther(string source, string key, string trashed) => OtherOf(source, key) is { } other && LibraryStore.ItemDir(other) is var at && There(at)
        && (!DeadLink(at) || LibraryService.IsSymlink(trashed));
    private static bool DeadLink(string at) => LibraryService.IsSymlink(at) && !Directory.Exists(at);
    internal static void DropDeadOther(string source, string key)
    {
        if (OtherOf(source, key) is not { } other || LibraryStore.ItemDir(other) is var at && !DeadLink(at) || LibraryService.IsSymlink(LibraryStore.ItemDir((source, key)))) return;
        try
        {
            LibraryStore.UpdateIndex(other.Source, idx =>
            {
                if (!DeadLink(at)) return false;
                File.Delete(at);
                Console.WriteLine($"library: restore: {source}/{key} is back; the link {other.Source}/{key}, which led nowhere, is gone");
                return LibraryStore.DropEntry(idx, key);
            });
        }
        catch (Exception e) when (e is IOException or UnauthorizedAccessException) { Console.WriteLine($"library: restore: {other.Source}/{key}: {e.Message}"); }
    }

    // a delete moved the folder and never took its entry out of the index
    private static bool EntryLeft(string source, string key, string file, Dictionary<string, LibMeta> idx) =>
        (idx.ContainsKey(key) || LibraryStore.KeptEntry(idx, key) != null) && There(Path.Combine(Path.GetDirectoryName(file)!, key))
        && !There(LibraryStore.ItemDir((source, key))) && Read(file, key) is { } e && OwnEntry(e, idx.GetValueOrDefault(key), LibraryStore.KeptEntry(idx, key));

    // Before anything gives a wallpaper with no entry a new one (serve's start), and when the list is read. A restore cut short
    // is ended: one whose entry was written, or changed since, keeps that. So is a delete: what the user deleted stays deleted,
    // whole in the trash. Each is judged under the index lock, which a delete holds from its record to its
    // folder's move and its entry's drop: judged outside it, that delete's record would go, and its folder be in no list.
    // Guard: scripts/test-trash-view.sh § cut short, § delete cut short, § list during a delete
    public static void Mend(bool start = false)
    {
        if (CutShort(start).Count == 0) return;
        LibraryService.Restoring(() =>
        {
            foreach (var (batch, source, key, file) in CutShort(start)) // again: a restore that was running has ended
                try
                {
                    bool has = false, deleted = false;
                    string trashed = Path.Combine(Path.GetDirectoryName(file)!, key), at = LibraryStore.ItemDir((source, key));
                    bool read = LibraryStore.UpdateIndex(source, idx =>
                    {
                        // a swap cut short with its folder in the trash: the link is the library's again, unless something has its place
                        if (LibraryService.IsSymlink(Aside(trashed)) && There(trashed))
                        {
                            if (There(at)) File.Delete(Aside(trashed)); else LibraryService.MoveNew(Aside(trashed), at);
                            if (Read(file, key) is { Returning: true } r) Stay(file, r with { Returning = false }, trashed);
                            return false;
                        }
                        if (start && EntryLeft(source, key, file, idx)) return deleted = LibraryStore.DropEntry(idx, key);
                        if (LeftBy(source, key, file) is not { } e) return false; // a delete's, over by now
                        if (!e.Returning)
                        {
                            Directory.Move(LibraryStore.ItemDir((source, key)), Path.Combine(Path.GetDirectoryName(file)!, key));
                            deleted = true;
                            return LibraryStore.DropEntry(idx, key);
                        }
                        // (the entry of a link the folder came back for is not its own)
                        bool swapped = LibraryService.IsSymlink(trashed) || LibraryService.IsSymlink(Aside(trashed));
                        has = (!swapped && (idx.ContainsKey(key) || LibraryStore.KeptEntry(idx, key) != null)) || (e.Raw == null && e.Meta == null);
                        if (has) return false;
                        LibraryStore.DropEntry(idx, key);
                        PutEntry(idx, key, e);
                        return true;
                    }, out bool written);
                    if (deleted) Console.WriteLine($"library: delete: {source}/{key}, cut short, is in the trash");
                    if (deleted || !read || !(has || written)) continue;
                    DropLink(trashed);
                    DropDeadOther(source, key);
                    File.Delete(file);
                    try { Directory.Delete(Path.GetDirectoryName(file)!); } catch { } // empty folders only
                    DropEmpty(batch);
                    Console.WriteLine($"library: restore: {source}/{key}, cut short, is back with its details");
                }
                catch (Exception x) when (x is IOException or UnauthorizedAccessException) { Console.WriteLine($"library: {source}/{key}, cut short: {x.Message}"); }
            return true;
        }, () => false); // the next start, or the next read of the list
    }

    // Said on disk before a restore or an Undo moves the folder: cut short right after, it isn't taken for a delete (Mend). One
    // that can't say so throws, and the wallpaper stays in the trash. Under the index lock.
    internal static void Return(string record, LibraryService.TrashedEntry e) =>
        Write(record, e with { Returning = true, Inode = e.Inode ?? Liascape.Web.LibraryFactsOps.InodeOf(Path.Combine(Path.GetDirectoryName(record)!, e.Key)) });
    // Its folder (`trashed`) is in the trash again, or never left it: the record as it was. One that couldn't go back is in the
    // library, and its record goes on saying so.
    internal static void Stay(string record, LibraryService.TrashedEntry e, string trashed)
    {
        if (!There(trashed) || Liascape.Web.LibraryFactsOps.InodeOf(trashed) is { } now && e.Inode is { } its && now != its) return;
        try { Write(record, e); }
        catch (Exception x) when (x is IOException or UnauthorizedAccessException) { Console.WriteLine($"library: trash: {record}: {x.Message}"); }
    }
    // whole or not at all, with the record's time, which stands for the delete's in an earlier build's. The temp file's short
    // name fits where the record's fills a file name.
    private static void Write(string record, LibraryService.TrashedEntry e)
    {
        var part = Path.Combine(Path.GetDirectoryName(record)!, $".{Guid.NewGuid():N}.tmp");
        try
        {
            var at = File.GetLastWriteTimeUtc(record);
            File.WriteAllText(part, JsonSerializer.Serialize(e));
            File.SetLastWriteTimeUtc(part, at);
            File.Move(part, record, overwrite: true);
        }
        catch { try { File.Delete(part); } catch { } throw; }
    }

    internal static void PutEntry(Dictionary<string, LibMeta> idx, string key, LibraryService.TrashedEntry e)
    {
        if (e.Raw != null) LibraryStore.PutKeptEntry(idx, key, new(e.Raw, e.RawField ?? ""));
        else if (e.Meta != null) idx[key] = e.Meta;
    }

    // One of several deleted copies of a wallpaper is back from the list: the user chose that copy, so no Undo may put another
    // one's details onto it. Every other copy's record says so on disk, where another process's Undo reads it too
    // (LibraryService.RestoreAll); they stay in the list. `back`: the restored one's record. Under the index lock the restore moved it
    // in: a delete of the restored wallpaper right after it isn't one of the others. Guard: scripts/test-trash-view.sh § copies
    private static void Supersede(string source, string key, string back)
    {
        try
        {
            // its one possible file in each batch, never a list of all records: this is asked once per restored wallpaper
            foreach (var batch in Batches())
                if (Path.Combine(batch, source, key + RecordSuffix) is var file && file != back && File.Exists(file)
                    && SourceDirOf(batch, source) != null && Read(file, key) is { ListOnly: false } e)
                    try { AtomicFile.WriteAllText(file, JsonSerializer.Serialize(e with { ListOnly = true })); }
                    catch (Exception x) when (x is IOException or UnauthorizedAccessException) { Console.WriteLine($"library: trash: {file}: {x.Message}"); }
        }
        catch (Exception x) when (x is IOException or UnauthorizedAccessException) { Console.WriteLine($"library: trash: {x.Message}"); }
    }
    private const string Unreadable = "Its saved details can't be read, so it can't be brought back.";

    // A `local/<id>` link into Steam's Workshop folder whose item is gone from there (unsubscribed since) while the folder
    // itself is there: not a drive that is away.
    private static bool SteamRemoved(string source, string folder, LibMeta? m)
    {
        if (source != LibraryStore.Local || Directory.Exists(folder) || !LibraryService.SteamsLink(folder, m?.LinkedTo, SettingsService.Load().WorkshopFolder)) return false;
        try { return new DirectoryInfo(folder).LinkTarget is { } t && Path.GetDirectoryName(Path.GetFullPath(t, Path.GetDirectoryName(folder)!)) is { } parent && Directory.Exists(parent); }
        catch { return false; }
    }

    // Where Steam has a `local/` item's files now, when its own link leads to nothing: Wallpaper Engine's library may have moved to
    // another drive since the delete. null: nowhere, or the link leads to a folder of the user's own. Guard: scripts/test-trash-view.sh § steam
    private static string? SteamsNow(string source, string link, LibMeta? m)
    {
        if (source != LibraryStore.Local) return null;
        var we = SettingsService.Load().WorkshopFolder;
        if (!LibraryService.SteamsLink(link, m?.LinkedTo, we)) return null;
        return WorkshopDownloader.SteamWorkshopRoots(we).Select(r => Path.Combine(r, Path.GetFileName(link))).FirstOrDefault(Directory.Exists);
    }

    // A restored link that leads to nothing leads to Steam's folder of today instead; when Steam has removed the item, to where it
    // will download it again. A folder that is only away (its drive) keeps its link.
    private static void Repoint(string source, string key, string link, LibMeta? m)
    {
        if (source != LibraryStore.Local || !LibraryService.IsSymlink(link) || Directory.Exists(link)) return;
        var target = SteamsNow(source, link, m);
        if (target == null && SteamRemoved(source, link, m) && SettingsService.Load().WorkshopFolder is { Length: > 0 } now && Directory.Exists(now)) target = Path.Combine(now, key);
        if (target == null || target == new DirectoryInfo(link).LinkTarget) return;
        var next = Path.Combine(Path.GetDirectoryName(link)!, $".{Guid.NewGuid():N}.tmp");
        try
        {
            File.CreateSymbolicLink(next, target);
            LibraryService.ReplaceLink(next, link);
            LibraryStore.UpdateIndex(source, idx => { if (idx.GetValueOrDefault(key) is not { } now) return false; now.LinkedTo = target; return true; });
            Console.WriteLine($"library: restore: {source}/{key} leads to {target} now");
        }
        catch (Exception x) when (x is IOException or UnauthorizedAccessException) { Console.WriteLine($"library: restore: {source}/{key}: {x.Message}"); try { File.Delete(next); } catch { } }
    }

    // An entry with no folder that is the record's own: a delete that couldn't take it out of the index file (a full disk, a
    // kill) left it. It holds nothing.
    private static bool OwnEntry(LibraryService.TrashedEntry e, LibMeta? live, LibIndex.Entry? kept) =>
        kept != null ? kept.Raw == e.Raw : live != null && e.Meta != null && JsonSerializer.Serialize(live) == JsonSerializer.Serialize(e.Meta);

    // Why the library has no place for it now, in words for the user; null when it has. Anything with its name counts, the same
    // wallpaper imported or downloaded again too: a folder, a link whose target is gone, an index entry alone (an import puts
    // a folder's new files in place while its entry stays). So does the same Workshop item under the library's other Workshop
    // folder (Steam's copy in local/, a download of its own in workshop/): it would be there twice. Only a link to the same
    // wallpaper gives its place to a deleted folder with the files (LibraryService.LinkInPlace).
    private static string? BlockedBy(string source, string key, LibraryService.TrashedEntry e, Dictionary<string, LibMeta> idx, string trashed)
    {
        bool steams = source is LibraryStore.Local or LibraryStore.Workshop;
        if (InOther(source, key, trashed)) return Again;
        if (LibraryService.LinkInPlace(source, e, trashed, idx)) return null;
        var live = idx.GetValueOrDefault(key);
        var kept = LibraryStore.KeptEntry(idx, key);
        if (!There(LibraryStore.ItemDir((source, key))) && ((live == null && kept == null) || OwnEntry(e, live, kept))) return null;
        if (steams) return Again;
        var from = kept != null ? LibraryService.SourceIn(kept.Raw) : LibraryService.SourceOf(live);
        if (from != null && from == (e.Raw != null ? LibraryService.SourceIn(e.Raw) : LibraryService.SourceOf(e.Meta))) return Again;
        return $"Another wallpaper, \"{live?.Title ?? key}\", has its name in your library now. This one can come back once that one is deleted.";
    }
    private const string Again = "It is in your library again. This older copy can come back once that one is deleted.";

    // What a restore needs to know before it takes the wallpaper's unsubscribe back (AppOps.RestoreTrashed): Gone, nothing by
    // that id is in the trash (any more); Blocked, it can't come back now; WorkshopId as the library would show it.
    public sealed record Look(bool Gone, string Title, string? Blocked, string? WorkshopId);
    public static Look LookAt(Id id)
    {
        var (source, key) = (id.Source!, id.Key!);
        if (SourceDirOf(BatchDir(id.Batch!), source) is not { } dir || !File.Exists(Path.Combine(dir, key + RecordSuffix)) || !There(Path.Combine(dir, key)))
            return new(true, key, null, null);
        if (Read(Path.Combine(dir, key + RecordSuffix), key) is not { } e) return new(false, key, Unreadable, null);
        var blocked = BlockedBy(source, key, e, LibraryStore.LoadIndex(source), Path.Combine(dir, key));
        if (blocked != null && !There(Path.Combine(dir, key))) return new(true, key, null, null); // that is itself: another restore has just taken it
        return new(false, e.Title ?? e.Meta?.Title ?? key, blocked,
            e.WorkshopId ?? e.Meta?.WorkshopId ?? (source is LibraryStore.Local or LibraryStore.Workshop ? key : null));
    }

    // Item: the wallpaper, back in the library; SteamRemoved: its link leads to nothing until Steam downloads it again.
    // Else Gone (another restore took it), or Why it stays in the trash as it was.
    public sealed record Outcome(LibraryItem? Item, bool SteamRemoved = false, bool Gone = false, string? Why = null);

    // One wallpaper back under its own name with its index entry as it was. Whether its name is free is asked under the index
    // lock, where no entry can appear meanwhile, and its folder moves in one step that fails when something has the name by
    // then (LibraryService.MoveNew): a download, which makes its folder before its entry and outside that lock, is never
    // written over. Its record leaves the trash only once the entry is in the index file; one that can't be written has the
    // folder back in the trash before the index lock ends, or the library's background passes would give it a new entry.
    // Guard: scripts/test-trash-view.sh § restore, § taken, § between
    public static Outcome Restore(Id id) => LibraryService.Restoring(() =>
    {
        var (source, key) = (id.Source!, id.Key!);
        string batchDir = BatchDir(id.Batch!);
        if (SourceDirOf(batchDir, source) is not { } dir) return new Outcome(null, Gone: true);
        string record = Path.Combine(dir, key + RecordSuffix), from = Path.Combine(dir, key), to = LibraryStore.ItemDir((source, key));
        if (!File.Exists(record) || !There(from)) return new Outcome(null, Gone: true);
        if (Read(record, key) is not { } e) return new Outcome(null, Why: Unreadable);
        string? why = null;
        try
        {
            Directory.CreateDirectory(LibraryStore.SourceDir(source));
            bool read = LibraryStore.UpdateIndex(source, _ =>
            {
                bool moved = false, swapped = false, entry = e.Raw != null || e.Meta != null;
                // its own write inside the outer one's lock, so the folder's way back is under that lock too
                LibraryStore.UpdateIndex(source, idx =>
                {
                    if ((why = BlockedBy(source, key, e, idx, from)) != null) return false;
                    LibraryService.TestPause("LIASCAPE_TEST_RESTORE_SLOW", key); // where a download could still take the name
                    Return(record, e);
                    if (LibraryService.LinkInPlace(source, e, from, idx)) { LibraryService.SwapIn(from, to); moved = swapped = true; }
                    else moved = LibraryService.MoveNew(from, to);
                    if (!moved) { why = BlockedBy(source, key, e, idx, from) ?? Again; return false; }
                    LibraryService.TestPause("LIASCAPE_TEST_RESTORE_MOVED", key); // the folder back, its entry not yet
                    if (swapped && entry) LibraryStore.DropEntry(idx, key); // the link's
                    PutEntry(idx, key, e);
                    return entry;
                }, out bool written);
                if (moved && entry && !written)
                {
                    why = "Your library's index couldn't be written. It is still in the trash.";
                    if (swapped) LibraryService.Swap(from, to); else LibraryService.MoveNew(to, from);
                }
                else if (moved) Supersede(source, key, record);
                return false;
            });
            if (!read) why = "Your library's index can't be read. It is still in the trash.";
        }
        catch (Exception x) when (x is IOException or UnauthorizedAccessException) { why = $"It couldn't be moved: {x.Message}"; }
        if (why != null)
        {
            Stay(record, e, from);
            Console.WriteLine($"library: restore: {source}/{key} stays in the trash: {why}");
            return new Outcome(null, Why: why);
        }
        _bytes.TryRemove(from, out _);
        if (!LibraryService.IsSymlink(to)) DropLink(from);
        DropDeadOther(source, key);
        try { File.Delete(record); } catch { }
        try { Directory.Delete(dir); } catch { } // empty folders only
        DropEmpty(batchDir);
        Console.WriteLine($"library: restore: {source}/{key} is back from the trash");
        Repoint(source, key, to, e.Meta);
        var path = e.VideoPath is { } p && LibraryStore.Locate(p) == (source, key) ? p : to;
        return new Outcome(LibraryService.LoadOne(source, key)
            ?? new LibraryItem { Title = e.Title ?? e.Meta?.Title ?? key, VideoPath = path, IsScene = e.IsScene, WorkshopId = e.WorkshopId ?? e.Meta?.WorkshopId },
            SteamRemoved: SteamRemoved(source, to, LibraryStore.LoadIndex(source).GetValueOrDefault(key)));
    }, () => new Outcome(null, Why: "Another Liascape window or command is restoring something right now. Try again in a moment."));

    // A batch that holds no wallpaper any more goes, with the note of its places; one that holds something stays as it is.
    internal static void DropEmpty(string batchDir)
    {
        try
        {
            if (!Directory.Exists(batchDir) || Directory.EnumerateDirectories(batchDir).Any()) return;
            File.Delete(Path.Combine(batchDir, PlacesFile));
            Directory.Delete(batchDir);
        }
        catch { }
    }

    // Whether the batch still has the wallpaper a library path named; `forUndo`: and an Undo may bring it back (Supersede). True
    // when that can't be told (the library is away).
    public static bool Holds(string batchDir, string videoPath, bool forUndo = false)
    {
        if (LibraryStore.Locate(videoPath) is not { } loc || !Directory.Exists(LibraryService.TrashPath)) return true;
        try
        {
            var dir = Path.Combine(batchDir, loc.Source);
            var record = Path.Combine(dir, loc.Key + RecordSuffix);
            return Directory.GetDirectories(batchDir).Contains(dir) && Directory.GetFiles(dir).Contains(record) && !(forUndo && Read(record, loc.Key) is { ListOnly: true });
        }
        catch { return true; }
    }

    // ---------- where the batch's wallpapers were on the playlist bars ----------
    // `places.json` in the batch: per bar ("all" or a screen's id) the name of the playlist it had, its wallpapers that were on it
    // (`Items`), what else was on it then (`Rest`, which tells an unnamed bar from another), and the bar's whole order, the ones
    // deleted before this batch included (`Order`): restored one by one, in any order, each still finds its neighbours.
    // The name is the one that playlist has now, not the one it had then: NamePlaces. Read, to be used later or changed, and
    // written only inside AppOps.HoldPlaylistOp, which a rename holds.
    public sealed record BarPlaces(string? Name, List<string> Items, List<string> Rest, List<string> Order)
    {
        public static BarPlaces Of(CustomPlaylist bar, HashSet<string> deleted) => new(bar.Name, bar.VideoPaths.Where(deleted.Contains).Distinct().ToList(),
            bar.VideoPaths.Where(p => !deleted.Contains(p)).ToList(), bar.VideoPaths.Distinct().ToList());

        // Whether a bar is still the one these places are on. A saved playlist is the same by its name. An unnamed bar says nothing
        // of itself: it is the same while everything else that was on it then, and is still in the library, is on it (more may have
        // joined); with nothing of that left, while it holds nothing but what it had then (its wallpapers come back one by one).
        // `here`: in the library still, as far as this question goes. `gone`: GoneOf, when many are asked. Guard: scripts/test-trash-view.sh § other bar
        public bool Same(CustomPlaylist? now, HashSet<string>? here = null, HashSet<string>? gone = null)
        {
            if (now == null) return false;
            if (!string.IsNullOrWhiteSpace(Name)) return PlaylistService.SameSaved(Name, now.Name);
            if (!string.IsNullOrWhiteSpace(now.Name)) return false;
            gone ??= LibraryStore.Removed(Rest.Where(p => here?.Contains(p) != true));
            var rest = Rest.Where(p => !gone.Contains(p)).ToList();
            return rest.Count > 0 ? rest.All(now.VideoPaths.ToHashSet().Contains) : now.VideoPaths.All(Order.ToHashSet().Contains);
        }
    }

    // `bar` with those of `order` that `which` picks and it lacks, each after its nearest neighbour before it in `order` that is on
    // the bar, else before the nearest one after it
    public static List<string> Into(List<string> bar, List<string> order, Func<string, bool> which)
    {
        var into = new List<string>(bar);
        var on = into.ToHashSet(StringComparer.Ordinal);
        for (int i = 0; i < order.Count; i++)
        {
            if (!which(order[i]) || !on.Add(order[i])) continue;
            int before = i - 1, after = i + 1;
            while (before >= 0 && !on.Contains(order[before])) before--;
            while (after < order.Count && !on.Contains(order[after])) after++;
            into.Insert(before >= 0 ? into.IndexOf(order[before]) + 1 : after < order.Count ? into.IndexOf(order[after]) : into.Count, order[i]);
        }
        return into;
    }

    // The places on `target`'s bar the deletes before this one kept, the newest first. Of the newest 50 batches: they give an
    // order, no more, and the trash is never emptied.
    public static IEnumerable<BarPlaces> PlacesBefore(string batchDir, string target)
    {
        List<string> files;
        try { files = Batches().Where(b => b != batchDir).Select(b => Path.Combine(b, PlacesFile)).Where(File.Exists).OrderByDescending(File.GetLastWriteTimeUtc).Take(50).ToList(); }
        catch (Exception e) when (e is IOException or UnauthorizedAccessException) { files = []; }
        foreach (var file in files)
            if (LoadPlaces(Path.GetDirectoryName(file)!).GetValueOrDefault(target) is { } places) yield return places;
    }

    public static void SavePlaces(string batchDir, Dictionary<string, BarPlaces> bars)
    {
        if (!Directory.Exists(batchDir)) return; // restored since: never a batch of nothing but places
        try { AtomicFile.WriteAllText(Path.Combine(batchDir, PlacesFile), JsonSerializer.Serialize(bars)); }
        catch (Exception e) { Console.WriteLine($"library: {batchDir}: its places on the playlists aren't saved: {e.Message}"); }
    }

    // A playlist's name changed: every batch's places that `which` picks (by bar) are under `name` from now on, so they stay that
    // playlist's and are never a later one's of the old name. A file rewritten keeps its time: PlacesBefore goes by it.
    // Guard: scripts/test-trash-view.sh § renamed
    public static void NamePlaces(Func<string, BarPlaces, bool> which, string name) => NamePlaces(AllPlaces(), which, name);

    // The unnamed bar `target`, holding `on`, has the name `name` now: the places that are still its (Same) too.
    public static void NameUnnamed(string target, List<string>? on, string name)
    {
        if (on is not { Count: > 0 }) return;
        var all = AllPlaces();
        var gone = GoneOf(all.Select(b => b.Bars.GetValueOrDefault(target)).OfType<BarPlaces>());
        var bar = new CustomPlaylist { VideoPaths = on };
        NamePlaces(all, (t, at) => t == target && string.IsNullOrWhiteSpace(at.Name) && at.Same(bar, gone: gone), name);
    }

    // For Same of many places: which of the wallpapers beside them the library has no more, asked once. Asked place by place it
    // reads the index each time, and the playlists' lock is held meanwhile (3 s for 400 batches in a library of 2000).
    public static HashSet<string> GoneOf(IEnumerable<BarPlaces> places, HashSet<string>? here = null) =>
        LibraryStore.Removed(places.Where(b => string.IsNullOrWhiteSpace(b.Name)).SelectMany(b => b.Rest).Where(p => here?.Contains(p) != true).Distinct());

    private static List<(string Batch, Dictionary<string, BarPlaces> Bars)> AllPlaces()
    {
        try { return Batches().Where(b => !LibraryService.IsSymlink(b) && File.Exists(Path.Combine(b, PlacesFile))).Select(b => (b, LoadPlaces(b))).ToList(); }
        catch (Exception e) when (e is IOException or UnauthorizedAccessException) { Console.WriteLine($"library: trash: its places on the playlists aren't renamed: {e.Message}"); return []; }
    }

    private static void NamePlaces(List<(string Batch, Dictionary<string, BarPlaces> Bars)> all, Func<string, BarPlaces, bool> which, string name)
    {
        foreach (var (batch, bars) in all)
        {
            var picked = bars.Where(b => which(b.Key, b.Value)).Select(b => b.Key).ToList();
            if (picked.Count == 0) continue;
            foreach (var target in picked) bars[target] = bars[target] with { Name = name };
            var file = Path.Combine(batch, PlacesFile);
            try
            {
                var at = File.GetLastWriteTimeUtc(file);
                SavePlaces(batch, bars);
                File.SetLastWriteTimeUtc(file, at);
            }
            catch (Exception e) when (e is IOException or UnauthorizedAccessException) { Console.WriteLine($"library: {file}: {e.Message}"); }
        }
    }

    public static Dictionary<string, BarPlaces> LoadPlaces(string batchDir)
    {
        try { return JsonSerializer.Deserialize<Dictionary<string, BarPlaces>>(File.ReadAllText(Path.Combine(batchDir, PlacesFile))) ?? []; }
        catch { return []; } // an earlier build's batch, or one whose wallpapers were on no bar
    }
}
