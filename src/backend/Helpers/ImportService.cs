using System;
using System.Collections.Concurrent;
using System.Collections.Generic;
using System.IO;
using System.Linq;
using System.Threading;
using System.Threading.Tasks;
using Liascape.Models;

namespace Liascape.Helpers;

// A source that can't be a wallpaper. Message is the log's; Reason tells the user why, in plain words. Final: this file never
// can as it is, so trying it again is pointless until it changes.
public sealed class ImportRefused(string message, string reason, bool final, Exception? inner = null) : Exception(message, inner)
{
    public string Reason => reason;
    public bool Final => final;
}

// A file, a Wallpaper Engine item folder or a Lively Wallpaper package from this PC into imported/<key> (POST
// /library/import, a folder import, a watched folder). The source stays where it is and is never written: the item holds a
// copy of it or a link to it, and a link is unlinked on delete (LibraryService.TryDeleteDir), never deleted through. The index names the source
// (SourceUrl "import:<path>"), so importing it again is the same item at the same key, in the form it already has.
// Every kind comes in through AdmitAsync and answers with the item as /library lists it (LibraryService.LoadOne); a kind
// adds only how its source is placed and what its index entry says.
// Guard: scripts/test-item-actions.sh § import, scripts/test-folder-import.sh
public static partial class ImportService
{
    public static readonly string[] ImageExtensions = [".png", ".jpg", ".jpeg", ".webp"];

    // One import at a time picks a key and fills it: two imports titled alike would otherwise both find the same key free.
    private static readonly SemaphoreSlim Gate = new(1, 1);

    // ffmpeg runs inside Gate (a picture's read check); one that hangs must not stop every later import
    private static readonly TimeSpan FfmpegLimit = TimeSpan.FromSeconds(60);

    private static string Ext(string path) => Path.GetExtension(path).ToLowerInvariant();

    // A video, gif or picture → imported/<key>/<key>.<ext> and its <key>.jpg thumbnail. A video or gif keeps its own
    // extension, so whatever tells a format by its name (the card's gif-or-video choice, /media's type, the "open in your
    // default app" check) sees what the file is; one the library doesn't look for (LibraryService.ImportedMediaExts) is
    // stored as .mp4, which the player plays whatever the container. A picture keeps its own bytes and extension under a
    // still's name (LibraryService.StillName: <key>.still.jpg, apart from the thumbnail), linked or copied like a video, once
    // ffmpeg could read it. `meta` adds to the item's index entry in the same write (a watched folder's mark). null when the
    // file isn't there.
    // `sourceId`: what the index names as its source in place of "import:<path>" (an import from a link: its address, which
    // its re-import finds). `take`: the file is the import's own (a link's download in the library's trash): moved in, never
    // copied or linked. `own`: the card picture and the moving preview its package brings (a gif or webp), instead of a frame
    // of the media. `told`: hears each step (ITold).
    public static async Task<LibraryItem?> ImportAsync(string sourcePath, string title, bool link = false, Action<LibMeta>? meta = null,
        string? sourceId = null, bool take = false, Pictures? own = null, ITold? told = null)
    {
        if (!File.Exists(sourcePath)) { Console.WriteLine($"import: {sourcePath}: the file isn't there"); return null; }
        string src = Path.GetFullPath(sourcePath);
        bool picture = ImageExtensions.Contains(Ext(src));
        string ext = picture || LibraryService.ImportedMediaExts.Contains(Ext(src)) ? Ext(src) : ".mp4";
        string MediaName(string name) => picture ? LibraryService.StillName(name, ext) : name + ext;

        sourceId ??= FolderScanner.ImportPrefix + src;
        string key = await AdmitAsync(sourceId, title, folder: false, async (item, name, fresh) =>
        {
            bool linked = Linked(item, name) ?? link;
            if (fresh)
            {
                // a placement that fails (a picture ffmpeg can't read) takes the folder it made with it: an empty imported/<key>
                // would hold the name from the next import of that title.
                // Guard: scripts/test-item-actions.sh § link "a picture whose bytes can't be read"
                if (!LibraryService.MakeNewDir(item)) throw new IOException($"the name {name} was taken meanwhile");
                try { await FillAsync(item, name, linked); }
                catch { LibraryService.DropNewDir(item); throw; }
                return;
            }
            if (own == null && !IsFolderItem(item)) { await FillAsync(item, name, linked); return; }
            // what was a Wallpaper Engine folder: a link to the user's own folder is never written through, and a copy's
            // project.json would still name the old file. The item's own folder is filled apart and takes its place whole. So
            // does a package's: a changed one may bring another kind of file, and the old one would still be found first.
            // Guard: scripts/test-folder-import.sh § linked, § lively "a changed zip"
            string stage = NewStage();
            try
            {
                await FillAsync(Directory.CreateDirectory(stage).FullName, name, linked);
                Replace(item, fresh, () => Directory.Move(stage, item));
            }
            finally { LibraryService.TryDeleteDir(stage); }
        }, (m, name) => { m.Title = name; meta?.Invoke(m); }, told);

        async Task FillAsync(string dir, string name, bool linked)
        {
            string media = Path.Combine(dir, MediaName(name));
            if (media == src) return;
            // a picture no decoder reads would be a wallpaper that never shows
            if (picture) await ReadableAsync(src);
            if (take) await PlaceAsync(media, (part) => { File.Move(src, part); return Task.CompletedTask; });
            else if (linked) await PlaceAsync(media, (part) => { File.CreateSymbolicLink(part, src); return Task.CompletedTask; });
            else await PlaceAsync(media, (part) => Task.Run(() => File.Copy(src, part)));
            // a gif's card moves by itself; a preview beside it would never show, and one titled "preview" has that very name
            // Guard: scripts/test-folder-import.sh § lively "titled preview"
            if (ext != ".gif" && own?.Preview is { } moving && Ext(moving) is ".gif" or ".webp")
                File.Copy(moving, Path.Combine(dir, "preview" + Ext(moving)));
        }

        string placed = Path.Combine(LibraryStore.SourceDir(LibraryStore.Imported), key, MediaName(key));
        await CardAsync(key, sourceId, async (made) =>
        {
            if (own?.Thumbnail is { } card) await ThumbnailAsync(card, made, picture: true);
            if (File.Exists(made)) return;
            DateTime? of = FileStamp.IsLink(placed) ? FileStamp.WriteTime(placed) : null;
            await ThumbnailAsync(placed, made, picture);
            if (of is { } at) StampCard(made, at);
        });
        return Landed(src, key);
    }

    // Who keeps an import's steps on disk (PendingImports.Batch). Placing: the item's key and source, right before anything is
    // written there (Mend). In: the source is in the library's index, its card picture still to make: from here the user can
    // delete it, so one the library no longer has was deleted
    public interface ITold { void Placing(string key, string source); void In(string source); }

    public sealed record Pictures(string? Thumbnail, string? Preview);

    // The item's card picture. Made outside Gate, so a slow ffmpeg holds up no other import (the item is listed without it
    // meanwhile), and moved in under it, only while the item is still this import's own folder: deleted meanwhile, its name may
    // be a link to the user's own folder by now, which nothing may write into. One that can't be made costs only itself.
    private static async Task CardAsync(string key, string sourceId, Func<string, Task> make)
    {
        string stage = NewStage(), made = Path.Combine(stage, "card.jpg");
        try
        {
            Directory.CreateDirectory(stage);
            await make(made);
            await Gate.WaitAsync();
            try
            {
                string item = Path.Combine(LibraryStore.SourceDir(LibraryStore.Imported), key);
                if (LibraryService.IsSymlink(item) || !Directory.Exists(item)
                    || LibraryStore.LoadIndex(LibraryStore.Imported).GetValueOrDefault(key)?.SourceUrl != sourceId) return;
                string card = Path.Combine(item, key + ".jpg");
                File.Delete(card);
                if (File.Exists(made)) File.Move(made, card);
            }
            finally { Gate.Release(); }
        }
        catch (Exception e) when (e is IOException or UnauthorizedAccessException) { Console.WriteLine($"import: {key}: no card picture: {e.Message}"); }
        finally { LibraryService.TryDeleteDir(stage); }
    }

    // ---- the card picture of a linked file replaced at its path ----
    // `card` = imported/<key>/<key>.jpg, made at the import from the file the item links to: that link, when its file is newer
    // (FileStamp) than the picture; else null. A package's own picture stays, and a watched folder's item is its watch's (it
    // imports the changed file again). One that couldn't be made waits for the file to change.
    // Guard: scripts/test-preview-backfill.sh case 10
    private static readonly ConcurrentDictionary<string, DateTime> _cardFailed = new(StringComparer.Ordinal);
    private static readonly ConcurrentDictionary<string, Lazy<Task<string?>>> _cardMaking = new(StringComparer.Ordinal);
    internal static string? StaleCard(string card)
    {
        if (LibraryStore.Locate(card) is not { Source: LibraryStore.Imported } at) return null;
        string item = LibraryStore.ItemDir(at);
        if (card != Path.Combine(item, at.Key + ".jpg") || LibraryService.IsSymlink(item)) return null;
        try
        {
            var made = File.GetLastWriteTimeUtc(card);
            foreach (var f in new DirectoryInfo(item).EnumerateFiles())
            {
                string ext = Ext(f.Name);
                bool media = LibraryService.ImportedMediaExts.Contains(ext) ? f.Name == at.Key + f.Extension
                    : LibraryService.StillExts.Contains(ext) && f.Name == LibraryService.StillName(at.Key, ext);
                if (!media || f.LinkTarget is not { } target || FileStamp.Away(f.FullName)) continue;
                var now = FileStamp.WriteTime(f);
                if (now <= made || (_cardFailed.TryGetValue(f.FullName, out var failed) && failed == now)) return null;
                var meta = LibraryStore.GetMeta(f.FullName);
                return meta?.SourceUrl == FolderScanner.ImportPrefix + target && meta.WatchedFrom == null ? f.FullName : null;
            }
        }
        catch (Exception e) when (e is IOException or UnauthorizedAccessException) { }
        return null;
    }
    // A linked file's card picture carries the time of the file it was made from, read before ffmpeg read that file: with its
    // own, one made while the file was replaced would count as the new file's.
    private static void StampCard(string made, DateTime of) { if (File.Exists(made)) File.SetLastWriteTimeUtc(made, of); }
    // makes it again; → the item's file when it did, null when there was nothing to do or it failed (the old picture stays).
    // `able`: whether a failure is the file's own (no full disk, ffmpeg there)
    internal static Task<string?> RefreshCardAsync(string card, bool background, Func<bool> able) =>
        StaleCard(card) is not { } media ? Task.FromResult<string?>(null)
            : _cardMaking.GetOrAdd(card, _ => new(() => Task.Run(async () =>
            {
                try
                {
                    if (LibraryStore.Locate(media) is not { } at || LibraryStore.GetMeta(media)?.SourceUrl is not { } source) return null;
                    var of = FileStamp.WriteTime(media);
                    await CardAsync(at.Key, source, async (made) =>
                    {
                        await ThumbnailAsync(media, made, ImageExtensions.Contains(Ext(media)), background);
                        if (!File.Exists(made)) throw new IOException("its new file gave none");
                        StampCard(made, of);
                    });
                    if (File.GetLastWriteTimeUtc(card) >= of)
                    {
                        Console.WriteLine($"import: {at.Key}: its file was replaced: card picture made again");
                        return media;
                    }
                    if (!ChildProcess.Stopped && !FileStamp.Away(media) && able()) _cardFailed[media] = of;
                    return null;
                }
                finally { _cardMaking.TryRemove(card, out Lazy<Task<string?>>? _); }
            }))).Value;

    // A Lively Wallpaper package (LivelyPackage.cs) → an item like a loose file's, its source the package: a folder's wallpaper
    // file linked or copied; a zip's always the library's own copy, unpacked into a staging folder under the library's trash
    // and moved in. LivelyInfo.json's author, description and page go in the index. A zip whose content isn't what it states
    // throws, lands nothing, and is remembered as refused. null when the package is gone.
    // Guard: scripts/test-folder-import.sh § lively
    public static async Task<LibraryItem?> ImportLivelyAsync(FolderScanner.Found f, bool link, Action<LibMeta>? meta = null, ITold? told = null)
    {
        if (f.Lively is not { } p) return null;
        bool zip = File.Exists(f.Path);
        string stage = NewStage();
        try
        {
            if (zip)
            {
                var u = await Task.Run(() => LivelyPackage.Unpack(f.Path, stage));
                p = u.Package with { File = u.Media, Thumbnail = u.Thumbnail, Preview = u.Preview };
            }
            return await ImportAsync(p.File, p.Title, link: link && !zip, sourceId: FolderScanner.ImportPrefix + f.Path, take: zip, own: new Pictures(p.Thumbnail, p.Preview), told: told,
                meta: (m) => { m.AuthorName = p.Author; m.Description = p.Description; m.PageUrl = p.Page; meta?.Invoke(m); });
        }
        catch (InvalidDataException e) when (zip)
        {
            // .NET's own words about a zip aren't the user's
            string why = LivelyPackage.Reasons.Is(e.Message) ? e.Message : LivelyPackage.Reasons.BadZip;
            LivelyPackage.Refuse(f.Path, why);
            throw new ImportRefused(e.Message, why, final: true, e);
        }
        catch (ImportRefused e) when (zip && e.Final) { LivelyPackage.Refuse(f.Path, e.Reason); throw; }
        finally { if (zip) LibraryService.TryDeleteDir(stage); }
    }

    // A Wallpaper Engine item folder (a scene, a preset, or a video beside its project.json) → imported/<key> itself: a link
    // to the folder, or a copy built in a staging folder under the library's trash and moved in
    // whole, so a copy cut short never shows as the item. A re-import keeps the item's form and copies a copy again (the
    // folder changed). null when the folder is gone or isn't an item folder.
    public static async Task<LibraryItem?> ImportFolderAsync(FolderScanner.Found f, bool link, Action<LibMeta>? meta = null, ITold? told = null)
    {
        if (!f.Folder || !Directory.Exists(f.Path)) { Console.WriteLine($"import: {f.Path}: the folder isn't there"); return null; }
        string src = Path.GetFullPath(f.Path);
        string key = await AdmitAsync(FolderScanner.ImportPrefix + src, f.Title, folder: true, async (item, name, fresh) =>
        {
            if (!(Linked(item, name) ?? link)) await CopyFolderInAsync(src, item, fresh);
            else if (fresh || new FileInfo(item).LinkTarget != src) Replace(item, fresh, () => File.CreateSymbolicLink(item, src));
        }, (m, _) =>
        {
            m.Title = f.Title;
            m.IsScene = f.Kind == "scene";
            m.WorkshopId = f.WorkshopId;
            meta?.Invoke(m);
        }, told);
        return Landed(src, key);
    }

    // the item as /library lists it; null, and a log line, when it is gone again already (deleted while its card was made)
    private static LibraryItem? Landed(string src, string key)
    {
        var item = LibraryService.LoadOne(LibraryStore.Imported, key);
        if (item == null) Console.WriteLine($"import: {src}: it was placed at imported/{key}, but the library has nothing to list there");
        return item;
    }

    // An import's way in, all under Gate: its key, `place` putting the source at imported/<key> (given the item's path,
    // its key, and whether the name was free: a download or an Undo can still take it, so `place` never writes into or removes
    // what it didn't make), then its index entry (SourceUrl, and what `describe` adds). The order is forced, not chosen: a key is only
    // known free while Gate is held, and the entry is written once its file is whole, so /library never lists an item with
    // nothing behind it and a placement that throws leaves the index as it was. `folder`: the source is a Wallpaper Engine
    // folder; an item that was the other kind keeps only what the user set, never the old file's facts. The key back.
    // An entry that can't be written fails the import, and a new item goes again: without its source in the index, importing
    // it once more would add a second one. Guard: scripts/test-folder-import.sh § meanwhile
    private static async Task<string> AdmitAsync(string sourceId, string title, bool folder, Func<string, string, bool, Task> place, Action<LibMeta, string> describe,
        ITold? told)
    {
        await Gate.WaitAsync();
        try
        {
            // a library no import has filled yet has no imported/ to place a link or a moved copy in
            Directory.CreateDirectory(LibraryStore.SourceDir(LibraryStore.Imported));
            string key = KeyFor(sourceId, title);
            string item = Path.Combine(LibraryStore.SourceDir(LibraryStore.Imported), key);
            bool fresh = !Taken(item), otherKind = !fresh && IsFolderItem(item) != folder;
            told?.Placing(key, sourceId);
            await place(item, key, fresh);
            LibraryStore.UpdateIndex(LibraryStore.Imported, (index) =>
            {
                var m = index.GetValueOrDefault(key) ?? new LibMeta();
                if (otherKind)
                    m = new LibMeta { Volume = m.Volume, Speed = m.Speed, Screens = m.Screens, Whitelist = m.Whitelist, AddedAt = m.AddedAt, WatchedFrom = m.WatchedFrom, SourceSig = m.SourceSig, DriveAt = m.DriveAt, DriveId = m.DriveId, DrivePlace = m.DrivePlace };
                m.SourceUrl = sourceId;
                describe(m, key);
                index[key] = m;
                return true;
            }, out bool written);
            if (!written)
            {
                if (fresh) LibraryService.TryDeleteDir(item);
                throw new IOException($"imported/{key} couldn't be written to the library's index");
            }
            told?.In(sourceId);
            return key;
        }
        finally { Gate.Release(); }
    }

    // The key this source already has, else the title's name made free with " (n)" (the way a file manager names a copy).
    // Never index.json, the source folder's own file. Under Gate.
    private static string KeyFor(string sourceId, string title)
    {
        foreach (var (key, m) in LibraryStore.LoadIndex(LibraryStore.Imported))
            if (m.SourceUrl == sourceId) return key;
        string dir = LibraryStore.SourceDir(LibraryStore.Imported);
        for (int n = 0; ; n++)
        {
            string candidate = LibraryService.ItemName(title, "imported", n);
            if (candidate != "index.json" && !Taken(Path.Combine(dir, candidate))) return candidate;
        }
    }

    // a link whose target is gone holds its name too
    private static bool Taken(string item) => Directory.Exists(item) || File.Exists(item) || LibraryService.IsSymlink(item);

    // the item is a Wallpaper Engine folder: a link to the user's own, or the library's copy of one
    private static bool IsFolderItem(string item) => LibraryService.IsSymlink(item) || File.Exists(Path.Combine(item, "project.json"));

    // The form an item has, which a re-import keeps, whatever its source is by now: a link (the item itself, or its file) or a
    // copy. null: nothing of it is there.
    private static bool? Linked(string item, string key)
    {
        if (IsFolderItem(item)) return LibraryService.IsSymlink(item);
        string? media = LibraryService.ImportedMediaExts.Select(e => key + e).Concat(ImageExtensions.Select(e => LibraryService.StillName(key, e)))
            .Select(n => Path.Combine(item, n)).FirstOrDefault(Taken);
        return media == null ? null : LibraryService.IsSymlink(media);
    }

    // A watched folder's item whose source has another path now, its drive mounted under another name
    public sealed record Move(string Key, string From, string To, string Root, Mounts.Mount On);

    // Those items at their sources' new paths: the same keys, so everything that names them stays. Each one's link first, then
    // its entry, in one index write: cut off in between, the entry still says the old path and the next pass does it again.
    // One deleted or imported from elsewhere meanwhile is left alone. Throws when a link or the index can't be written.
    // Guard: scripts/test-folder-import.sh § drive: back under another mount name
    internal static async Task FollowAsync(List<Move> moves)
    {
        await Gate.WaitAsync();
        string stage = NewStage();
        try
        {
            int n = 0;
            LibraryStore.UpdateIndex(LibraryStore.Imported, (index) =>
            {
                foreach (var v in moves)
                {
                    if (!index.TryGetValue(v.Key, out var m) || m.WatchedFrom == null || m.SourceUrl != FolderScanner.ImportPrefix + v.From) continue;
                    string item = Path.Combine(LibraryStore.SourceDir(LibraryStore.Imported), v.Key);
                    // the item's folder is the link, or its media file is (in a Lively package: a file inside the source)
                    if ((LibraryService.IsSymlink(item) ? item : LibraryService.LinkedFile(item, v.Key)) is { } link && new FileInfo(link).LinkTarget is { } was
                        && (was == v.From || was.StartsWith(v.From + "/", StringComparison.Ordinal)))
                    {
                        // the same file, not a replaced one (FileStamp): what was made and measured from it stays
                        var at = File.GetLastWriteTimeUtc(link);
                        LibraryService.Relink(link, v.To + was[v.From.Length..], stage);
                        if (link != item && FileStamp.ChangedAt(link) is { } file && file <= at) File.SetLastWriteTimeUtc(link, at);
                    }
                    m.SourceUrl = FolderScanner.ImportPrefix + v.To;
                    m.WatchedFrom = v.Root;
                    m.DriveAt = v.On.At; m.DriveId = v.On.Id; m.DrivePlace = v.On.Place;
                    n++;
                }
                return n > 0;
            }, out bool written);
            if (n > 0 && !written) throw new IOException("the library's index couldn't be written");
        }
        finally { LibraryService.TryDeleteDir(stage); Gate.Release(); }
    }

    private static string NewStage() => Path.Combine(LibraryService.TrashPath, $"import-{Guid.NewGuid():N}"[..15]);

    // The staging folders on disk; at startup, before any import or download, all left by a run that was cut off: an import's,
    // a download's (DownloadHelper.FetchAsync), a pasted link's (LinkImportOps.DirectAsync), a Workshop folder's copy
    // (LibraryService.CopyToTrash) and an item deleted for good (LibraryService.TakeAway). By their whole names, so never one
    // that may hold the only copy of an item: an import's "-old" one (Replace), a keep-…, relink-…, redl-… or redl-old-… one,
    // a batch that waits for its Undo.
    // Guard: scripts/test-item-actions.sh § browse download, § workshop copy
    internal static List<string> LeftStages()
    {
        try { return Directory.GetDirectories(LibraryService.TrashPath).Where(d => StageName().IsMatch(Path.GetFileName(d))).ToList(); }
        catch (Exception e) when (e is IOException or UnauthorizedAccessException) { return []; }
    }
    [System.Text.RegularExpressions.GeneratedRegex(@"^(import-[0-9a-f]{8}|(download|link|copy|gone)-[0-9a-f]{32})\z")]
    private static partial System.Text.RegularExpressions.Regex StageName();

    // The item an import was cut off in (the app killed, a power cut), at startup before any other import: `key` was that
    // import's (ITold.Placing). A file half copied goes. A folder with no index entry is that import's own: whole, it
    // gets its entry, so importing its source again is the same item, not a second one beside it; else it goes.
    // Guard: scripts/test-folder-import.sh § cut off
    internal static void Mend(string key, string sourceId)
    {
        string item = Path.Combine(LibraryStore.SourceDir(LibraryStore.Imported), key);
        if (!Taken(item)) return;
        if (!LibraryService.IsSymlink(item))
            foreach (var part in Directory.GetFiles(item).Where(f => PartName().IsMatch(f))) File.Delete(part);
        LibraryStore.UpdateIndex(LibraryStore.Imported, (index) =>
        {
            if (index.ContainsKey(key) || LibraryStore.KeptEntry(index, key) != null) return false;
            if (LibraryService.LoadOne(LibraryStore.Imported, key) == null) { LibraryService.TryDeleteDir(item); return false; }
            index[key] = new LibMeta { Title = key, SourceUrl = sourceId };
            return true;
        });
    }

    // PlaceAsync's side file; after the media's name and with a media extension behind it too, as earlier builds named it: one
    // left in an item's folder would be taken for its media
    [System.Text.RegularExpressions.GeneratedRegex(@"\.[0-9a-f]{32}\.part(\.[^./]+)?$")]
    private static partial System.Text.RegularExpressions.Regex PartName();

    // `put` makes what comes at `item` in place of what is there, which is back as it was when `put` throws. A link is only
    // ever unlinked: nothing behind it is touched. `fresh`: the name was free, and what has it by now isn't this import's to
    // replace: `put` then throws (a link or a folder is never made over another).
    private static void Replace(string item, bool fresh, Action put)
    {
        if (fresh) { put(); return; }
        string? link = new FileInfo(item).LinkTarget;
        string? previous = link == null && Directory.Exists(item) ? NewStage() + "-old" : null;
        if (link != null) File.Delete(item);
        else if (previous != null)
        {
            Directory.CreateDirectory(LibraryService.TrashPath);
            Directory.Move(item, previous);
        }
        try { put(); }
        catch
        {
            if (link != null) File.CreateSymbolicLink(item, link);
            else if (previous != null) Directory.Move(previous, item);
            throw;
        }
        if (previous != null) LibraryService.TryDeleteDir(previous);
    }

    // Whether the library's own copy at imported/<key> holds what `f` is now, byte for byte. A file's copy is the file under
    // another name, whatever its kind; of a Lively package only its wallpaper file is kept as it is; a Wallpaper Engine folder's
    // copy is every file of it, except one the item's card picture is written over. Stops at the first difference. null: can't
    // tell (one that can't be read, gone meanwhile, `stop`).
    // Guard: scripts/test-folder-import.sh § watch "back with a new date"
    internal static bool? SameAsCopy(FolderScanner.Found f, string key, Func<bool> stop)
    {
        string item = Path.Combine(LibraryStore.SourceDir(LibraryStore.Imported), key);
        try
        {
            if (f.Folder) return Tree(f.Path, item, top: true);
            string src = f.Lively?.File ?? f.Path;
            bool picture = ImageExtensions.Contains(Ext(src));
            string copy = Path.Combine(item, picture ? LibraryService.StillName(key, Ext(src)) : key + (LibraryService.ImportedMediaExts.Contains(Ext(src)) ? Ext(src) : ".mp4"));
            if (!File.Exists(copy)) return false;
            if (f.Lively == null || !LivelyPackage.IsZipName(f.Path) || !File.Exists(f.Path)) return Files(src, copy);
            return LivelyPackage.ReadMedia(f.Path, src, (from, length) =>
            {
                using var c = Open(copy);
                return length == c.Length ? Streams(from, c) : false;
            });
        }
        catch (Exception e) when (e is IOException or UnauthorizedAccessException or InvalidDataException)
        {
            Console.WriteLine($"import: {f.Path}: can't be compared with imported/{key} yet: {e.Message}");
            return null;
        }

        static FileStream Open(string p) => new(p, FileMode.Open, FileAccess.Read, FileShare.ReadWrite | FileShare.Delete, 1, FileOptions.SequentialScan);

        bool? Files(string a, string b)
        {
            using var x = Open(a);
            using var y = Open(b);
            return x.Length == y.Length ? Streams(x, y) : false;
        }

        bool? Streams(Stream a, Stream b)
        {
            var x = new byte[1 << 20];
            var y = new byte[1 << 20];
            while (true)
            {
                if (stop()) return null;
                int n = a.ReadAtLeast(x, x.Length, throwOnEndOfStream: false);
                if (n != b.ReadAtLeast(y, y.Length, throwOnEndOfStream: false) || !x.AsSpan(0, n).SequenceEqual(y.AsSpan(0, n))) return false;
                if (n == 0) return true;
            }
        }

        // a linked sub-folder was never copied (LibraryService.CopyTree)
        bool? Tree(string dir, string copy, bool top)
        {
            foreach (var file in Directory.GetFiles(dir))
            {
                string name = Path.GetFileName(file), at = Path.Combine(copy, name);
                if (top && name == key + ".jpg") continue;
                if (!File.Exists(at)) return false;
                if (Files(file, at) is not true and var no) return no;
            }
            foreach (var sub in Directory.GetDirectories(dir))
                if (!LibraryService.IsSymlink(sub) && Tree(sub, Path.Combine(copy, Path.GetFileName(sub)), top: false) is not true and var no) return no;
            return true;
        }
    }

    // `dest` appears whole or not at all: written as a side file, then renamed over it. The side file has no media extension:
    // a listing takes any video in an item's folder for the item's own (guard: scripts/test-folder-import.sh § meanwhile). Its
    // name is its own, not dest's and more, which a long title leaves no room for (LibraryService.ItemName).
    private static async Task PlaceAsync(string dest, Func<string, Task> write)
    {
        string part = Path.Combine(Path.GetDirectoryName(dest)!, $".{Guid.NewGuid():N}.part");
        try
        {
            await write(part);
            File.Move(part, dest, overwrite: true);
        }
        catch
        {
            try { File.Delete(part); } catch { }
            throw;
        }
    }

    // a picture ffmpeg decodes (one frame, nothing written), else ImportRefused; one that is gone or can't be opened throws
    // what opening it would (ffmpeg's exit doesn't tell them apart)
    internal static async Task ReadableAsync(string src)
    {
        var read = await Ffmpeg(["-v", "error", "-i", src, "-frames:v", "1", "-f", "null", "-"]);
        if (read.Ok) return;
        string log = $"ffmpeg couldn't read {Path.GetFileName(src)} as a picture";
        if (read.Exit == null) throw new ImportRefused(log + " (not installed, or out of time)", "The picture couldn't be checked: ffmpeg isn't installed, or didn't answer in time", final: false);
        if (!File.Exists(src)) throw new FileNotFoundException(log, src);
        if (new FileInfo(src).Length > 0 && Liascape.Web.ApiSecurity.ReadHead(src, 1) == null) throw new UnauthorizedAccessException(log);
        throw new ImportRefused(log, "It can't be read as a picture: it's damaged, or not a picture", final: true);
    }

    private static async Task CopyFolderInAsync(string src, string item, bool fresh)
    {
        string stage = NewStage();
        try
        {
            await Task.Run(() => LibraryService.CopyTree(src, stage));
            Replace(item, fresh, () => Directory.Move(stage, item));
        }
        catch { LibraryService.TryDeleteDir(stage); throw; }
    }

    // A picture's thumbnail is the picture scaled down. A video's is its first frame that is neither near-black nor near-white
    // (signalstats' mean luma between 30 and 225: a fade-in's black frame tells nothing), else the frame at 1 s, else the
    // first frame. No file at all when ffmpeg gave no whole one (`thumb` is a .jpg). Also a downloaded still's that came with
    // no thumbnail (DownloadHelper.FetchAsync).
    internal static async Task ThumbnailAsync(string media, string thumb, bool picture, bool background = false)
    {
        const string scale = "scale=320:-1";
        const string notBlankFrame = "signalstats,metadata=select:key=lavfi.signalstats.YAVG:value=30:function=greater,"
            + "metadata=select:key=lavfi.signalstats.YAVG:value=225:function=less," + scale;
        var tries = new List<string[]>();
        if (!picture)
        {
            tries.Add(["-i", media, "-vf", notBlankFrame]);
            tries.Add(["-ss", "1", "-i", media, "-vf", scale]);
        }
        tries.Add(["-i", media, "-vf", scale]);
        foreach (var input in tries)
        {
            try { File.Delete(thumb); } catch { }
            if ((await Ffmpeg(["-y", .. input, "-frames:v", "1", thumb], background)).Ok && ImageFile.Whole(thumb)) return;
        }
        try { File.Delete(thumb); } catch { } // what the last one left when it broke off
    }

    // `background`: the previews made ahead of their cards (PreviewBackfill.cs)
    private static Task<ChildProcess.Result> Ffmpeg(string[] args, bool background = false) =>
        background ? ChildProcess.RunAsync("nice", ["-n", "19", "ionice", "-c3", "ffmpeg", "-nostdin", .. args], FfmpegLimit)
            : ChildProcess.RunAsync("ffmpeg", ["-nostdin", .. args], FfmpegLimit);
}
