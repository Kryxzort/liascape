using System;
using System.Collections.Generic;
using System.IO;
using System.Linq;
using System.Text;
using System.Text.Json;
using System.Text.Json.Serialization;

namespace Liascape.Helpers;

// One JSON index per source folder under the library, holding each item's metadata, per-item
// volume/speed overrides, and dedup keys. Keyed by the item's folder name (<id> for workshop/local,
// <name> for web/imported). null Volume/Speed = "use global" (the key is simply absent when
// serialized → WhenWritingNull). Layout: library/<source>/<key>/<media>.
public sealed class LibMeta
{
    public string? SourceUrl { get; set; }   // web page URL (dedup) — null for workshop/local (id = folder)
    public string? Title { get; set; }
    public bool IsScene { get; set; }
    public string? WorkshopId { get; set; }
    // where the `local/<id>` link Liascape made leads, as written into it: a link that leads anywhere else is the user's own
    // (LibraryService.SteamsLink). Written with the link, by whoever makes or moves it.
    public string? LinkedTo { get; set; }
    public int? Volume { get; set; }          // null = use global
    public double? Speed { get; set; }        // null = use global
    // EBU R128 loudness measured once (ffmpeg loudnorm pass 1) → normalizes loudness between videos.
    // All four present = measured; absent = not analyzed. Target-independent (gain applied live).
    public double? LoudnessI { get; set; }      // integrated loudness (LUFS)
    public double? LoudnessTP { get; set; }     // true peak (dBTP)
    public double? LoudnessLRA { get; set; }    // loudness range (LU)
    public double? LoudnessThresh { get; set; } // measurement threshold
    public bool? LoudnessSkip { get; set; }     // true = no audio track → nothing to normalize, don't retry
    // the file those were measured from (FileStamp.Of): another one at its path is measured again. "" = known to be another
    // file's. null = measured before this was kept: LibraryService.EnsureLoudnessAsync. Never a scene's.
    public string? LoudnessFile { get; set; }
    // A WE scene's loudness (liascape-player only — .claude/rules/backend/library.md § Loudness): kept PER AUDIO CONFIGURATION, keyed by
    // the offline estimator's `fingerprint` of the scene's sound under its user properties (`liascape-player
    // scene-loudness`; a property that changes no sound keeps it). Each entry holds the estimate (computed from the
    // scene's files on import / Settings → Sound → "Pre-measure scenes") and the live measurement (the player's `scene.loudness`
    // reports, refined on every play up to its cap). SceneLoudnessFp = the CURRENT configuration's fingerprint (null =
    // never estimated: reports go under "" until it is). LoudnessI / LoudnessTP above are the APPLIED value of the
    // current configuration — its live measurement once it has a report, else its estimate (0.5 LU hysteresis
    // within one configuration; a configuration change jumps to the new one's value) — LoudnessI = LUFS,
    // LoudnessTP = the SAMPLE peak (dBFS, ≤ the true peak); no LRA/Thresh, so ReadLoudness (the video loudnorm path)
    // never takes a scene's.
    public Dictionary<string, SceneLoudnessEntry>? SceneLoudness { get; set; }
    public string? SceneLoudnessFp { get; set; }
    // A scene's system fonts this machine showed with another family at its last load under liascape-player (the player's
    // `scene.fonts`: "Consolas" shown with "Cascadia Mono"); absent = every one installed, or never played there.
    public List<FontStandIn>? FontStandIns { get; set; }
    public bool Crashed { get; set; }
    // Unix milliseconds the user last lifted that mark: a break the player reports from before it (its outbox repeats what
    // wasn't acked) marks nothing again (LiascapePlayerMedia.OnOutboxEvent)
    public long? CrashClearedAt { get; set; }
    public bool Whitelist { get; set; }
    // A scene's user-property overrides (project.json general.properties → name → value in WE's encoding:
    // bool, number, "r g b", combo key, text — SceneProperties). null/absent = every property at the scene's
    // own default. Sent to the player at every open + live (`scene_props`).
    public Dictionary<string, JsonElement>? SceneProps { get; set; }
    // "Set per screen": what a place ("all" = the screens following All, else a screen's Id) has instead of the values above
    // (`At`). Empty = chosen, nothing differs yet; null = the same on every screen. An Id the screens file doesn't know is
    // never read, and goes with the item's next save (LibraryService.InPlace).
    public Dictionary<string, PlaceValues>? Screens { get; set; }

    // This entry as it plays on `place`: its value there, else its own (volume, speed, each scene property), and the
    // loudness of the sound its scene has there. The index's own entry is never changed by it.
    // Guard: player-selftest ItemPlaceAssertions
    public LibMeta At(string place)
    {
        if (Screens == null || !Screens.TryGetValue(place, out var v)) return this;
        var m = (LibMeta)MemberwiseClone();
        m.Volume = v.Volume ?? Volume;
        m.Speed = v.Speed ?? Speed;
        if (v.SceneProps is not { Count: > 0 } here) return m;
        m.SceneProps = SceneProps == null ? new() : new(SceneProps);
        foreach (var (name, value) in here) m.SceneProps[name] = value;
        if (v.SceneLoudnessFp != null) LibraryService.TakeSceneConfiguration(m, v.SceneLoudnessFp);
        return m;
    }

    // This entry with the loudness of its scene's configuration `fp`; null = none is known for it
    public LibMeta? InConfiguration(string fp)
    {
        if (SceneLoudness?.ContainsKey(fp) != true) return null;
        var m = (LibMeta)MemberwiseClone();
        LibraryService.TakeSceneConfiguration(m, fp);
        return m;
    }
    public string? Resolution { get; set; }
    public string? AgeRating { get; set; }
    public string? YoutubeUrl { get; set; }
    // Unix seconds the item's Steam page was last READ and showed no trailer (Web/LibraryFactsOps — re-checked after 30 days, an
    // author may add one); absent = never checked, or every check so far failed (offline …) → tried again next start.
    public long? TrailerCheckedAt { get; set; }
    // Unix seconds Steam's servers last said they have no public item with this id (removed, private) when asked for its
    // tags (Web/LibraryFactsOps — asked again after 30 days); absent = never asked, a failed ask, or found (Tags holds them).
    public long? TagsCheckedAt { get; set; }
    // The media's frame size read from the file itself ("W x H"; "" = it has none: no video stream, a scene without a fixed
    // projection) and the file state it was read at (FrameSizeOf = "<bytes>:<mtime ticks>": a changed file is read again).
    // Read only for an item whose Steam tags carry no resolution (Web/LibraryFactsOps); the filter column's Resolution group
    // shows it bucketed (WorkshopTags.ResolutionTagOf).
    public string? FrameSize { get; set; }
    public string? FrameSizeOf { get; set; }
    // The item's size on disk: the bytes of every file in its folder (a `local/<id>` link measured at Steam's folder it points
    // to, nothing outside it followed, a hard-linked file once) and the folder state it was measured at (DiskBytesOf = its
    // real path + the newest write time of the folder and its direct entries: a moved link or a changed file is measured
    // again). Measured in the background (Web/LibraryFactsOps), never on a request.
    public long? DiskBytes { get; set; }
    public string? DiskBytesOf { get; set; }
    public string? PageUrl { get; set; }
    public string? AuthorName { get; set; }
    public string? Description { get; set; }
    public long? FileSizeBytes { get; set; }
    public long? Subscriptions { get; set; }
    public long? Favorites { get; set; }
    // Steam's Workshop tags: saved at a download, or asked once for an auto-imported item (Web/LibraryFactsOps); absent =
    // not known (a non-Workshop item, or not asked yet: the item's project.json speaks meanwhile).
    public string[]? Tags { get; set; }
    // Unix seconds the item came into the library, saved only when its files were made again after that (a `local/<id>` link
    // turned into the library's own copy: LibraryService.KeepOwnCopy), so it keeps its place in "date added"; absent = the
    // media file's own date.
    public long? AddedAt { get; set; }
    // An item a watched folder brought in (Web/FolderWatch.cs): that folder (its source = SourceUrl "import:<path>"), and its
    // source's state at the last import (FolderScanner.Found.Sig: a change imports it again). Only an item that carries the
    // mark ever leaves the library with its source; absent = imported once, never touched by a watch. A SourceSig alone: a
    // copy whose source went, and the state it was made from.
    public string? WatchedFrom { get; set; }
    public string? SourceSig { get; set; }
    // Where the drive of a watched folder's file was mounted and which one it was (Mounts), so that a file whose drive is away
    // isn't taken for a deleted one, and its path there, which finds it again when the drive is back under another mount name
    // (FolderImportOps.FollowDrives); absent = on the system's own file system.
    public string? DriveAt { get; set; }
    public string? DriveId { get; set; }
    public string? DrivePlace { get; set; }
    // A preset's base as its download found it (Steam's details of the base): its kind ("scene", "web", …: one that isn't
    // a scene greys the preset before any base folder exists) and its title (the preset's "Uses:" while the base has no
    // title of its own or isn't here). Absent = not known; the base folder speaks (Helpers/Presets.cs).
    public string? BaseKind { get; set; }
    public string? BaseTitle { get; set; }
}

// A wallpaper's own values on one place, over the ones it has everywhere (LibMeta.Screens); null = none there.
public sealed class PlaceValues
{
    public int? Volume { get; set; }
    public double? Speed { get; set; }
    public Dictionary<string, JsonElement>? SceneProps { get; set; }
    // the audio configuration of the scene with those (LibMeta.SceneLoudness); null = not planned yet: the entry's own
    public string? SceneLoudnessFp { get; set; }
    public bool Any => Volume != null || Speed != null || SceneProps is { Count: > 0 };
}

// A font a scene asks for (Font, a family) and the family fontconfig showed it with (Shown).
public sealed class FontStandIn
{
    public string Font { get; set; } = "";
    public string Shown { get; set; } = "";
}

// One audio configuration's loudness (LibMeta.SceneLoudness[fingerprint]).
public sealed class SceneLoudnessEntry
{
    public SceneLoudnessEstimate? Estimate { get; set; }
    public SceneLoudnessLive? Live { get; set; }
}

// The offline estimate (`liascape-player scene-loudness`): Lufs null = the configuration plays no sound.
public sealed class SceneLoudnessEstimate
{
    public double? Lufs { get; set; }
    public double? PeakDbfs { get; set; }
    // the estimated histogram scaled to 10 s of audible play (the CLI's `seed.state`): a new source's
    // `loudness_seed` while the configuration has no live measurement — the first live report outweighs it 6:1
    public JsonElement? Seed { get; set; }
    public string? Confidence { get; set; }     // high | medium | low
    public string[]? Notes { get; set; }        // the confidence notes (the UI shows the first when low)
    public double? LufsIfCoherent { get; set; } // the upper bound when equal-length tracks may be one recording
    public string? Model { get; set; }
    public int V { get; set; } = 1;             // this record's format
    public DateTime? At { get; set; }
}

// The live measurement (the player's `scene.loudness`, cumulative over every play of this configuration): `State` =
// its BS.1770 block-loudness histogram + peak (opaque here — the next source's `loudness_seed`), `Seconds` = the
// audible seconds it covers, `Partial` = less than the window (switched away early on a first play).
public sealed class SceneLoudnessLive
{
    public JsonElement? State { get; set; }
    public double Seconds { get; set; }
    public double Lufs { get; set; }
    public double? PeakDbfs { get; set; }
    public bool? Partial { get; set; }
}

// A source's index as ReadIndex read it: the entries it could read, and the ones it couldn't (`Unread`: each one's JSON
// exactly as the file has it, and the field that stopped it), which SaveIndex writes back as they are.
public sealed class LibIndex : Dictionary<string, LibMeta>
{
    public sealed record Entry(string Raw, string Field);
    public Dictionary<string, Entry> Unread { get; } = new(StringComparer.Ordinal);
}

// The index file holds no JSON object (a syntax error, a top-level array): not one entry of it can be read.
public sealed class IndexNotJsonException(string path, string why) : JsonException($"{path} isn't JSON: {why}")
{
    public string Why { get; } = why;
}

public static class LibraryStore
{
    public const string MotionBgs = "motionbgs", Moewalls = "moewalls", Desktophut = "desktophut", Wallhaven = "wallhaven",
        Imported = "imported", Workshop = "workshop", Local = "local";
    public static readonly string[] Sources = { MotionBgs, Moewalls, Desktophut, Wallhaven, Imported, Workshop, Local };

    // $XDG_DATA_HOME/liascape/library: every source's folder
    public static string Root => Path.Combine(AppDirs.Data, "library");
    public static string SourceDir(string source) => Path.Combine(Root, source);
    private static string IndexPath(string source) => Path.Combine(SourceDir(source), "index.json");

    private static readonly object _lock = new();
    private static readonly JsonSerializerOptions _json = new()
    {
        WriteIndented = true,
        DefaultIgnoreCondition = JsonIgnoreCondition.WhenWritingNull, // absent volume/speed == "use global"
        PropertyNamingPolicy = JsonNamingPolicy.CamelCase,
    };

    // Atomic save + a retried load (AtomicFile): written in place, a read mid-save (every switch's override,
    // /settings, /library, SetMeta's own read-modify-write) got an EMPTY index — every override read as
    // "follows the global", and a SetMeta then saved that empty index + one entry over everything.
    public static Dictionary<string, LibMeta> LoadIndex(string source)
    {
        try { return ReadIndex(source); }
        catch (IndexNotJsonException e) { NoteNotJson(source, e.Why); return new LibIndex(); }
        catch (Exception e) { NoteUnreadable(source, e.Message); return new(); }
    }

    // The entries whose item is in the library: its folder, or its link, whether what that leads to is there or not. An entry
    // alone is no item: a removal for good that was cut short left it, or the user took the folder away by hand. Whoever asks
    // "does the library have this already?" asks here, so the item can come in again; it then finds its settings, for the entry
    // itself is never dropped: a lost one can't be had back. Guard: scripts/test-folder-import.sh § entry left
    public static IEnumerable<KeyValuePair<string, LibMeta>> Held(string source) =>
        LoadIndex(source).Where(e => LibraryTrash.There(ItemDir((source, e.Key))));

    // A writer's read (under the index lock and its FileLock): an index that isn't JSON is set aside whole as
    // index.json.bad-<time> before a fresh one starts, never written over (it holds every entry, a hand edit's typo
    // away from readable); null = it couldn't be set aside, and the write is refused. Guard: scripts/test-library-facts.sh § 9
    // An index that can't be read at all (an IO error, a file it isn't allowed to read) refuses the write too (null): taken
    // for an empty one, the write's own entry would replace every other. Guard: scripts/test-library-facts.sh § 10
    private static Dictionary<string, LibMeta>? LoadForWrite(string source)
    {
        try { return ReadIndex(source); }
        catch (IndexNotJsonException e)
        {
            var path = IndexPath(source);
            var aside = $"{path}.bad-{DateTime.UtcNow:yyyyMMdd'T'HHmmss'Z'}";
            for (int n = 2; File.Exists(aside); n++) aside = $"{path}.bad-{DateTime.UtcNow:yyyyMMdd'T'HHmmss'Z'}-{n}";
            try { File.Move(path, aside); }
            catch (Exception m)
            {
                Console.WriteLine($"library: {source}/index.json isn't JSON ({e.Why}) and couldn't be set aside ({m.Message}): nothing written");
                return null;
            }
            Console.WriteLine($"library: {source}/index.json isn't JSON ({e.Why}); set aside as {Path.GetFileName(aside)}, and a fresh index started");
            var fresh = new LibIndex();
            NoteUnread(source, fresh);
            return fresh;
        }
        catch (Exception e) { NoteUnreadable(source, e.Message); return null; }
    }

    // Drop key's entry, read or kept unread: the user asked for the item gone (Remove, LibraryService.Trash), so no ghost
    // stays for a later item with that key. Guard: scripts/test-library-facts.sh § 8
    public static bool DropEntry(Dictionary<string, LibMeta> idx, string key)
    {
        bool dropped = idx.Remove(key);
        if (idx is LibIndex li) dropped |= li.Unread.Remove(key);
        return dropped;
    }

    // whether the item's entry is one this build can't read (kept as it is): SetMeta saves nothing for it
    public static bool IsKeptEntry(string mediaPath) =>
        Locate(mediaPath) is { } loc && LoadIndex(loc.Source) is LibIndex li && li.Unread.ContainsKey(loc.Key);

    // key's entry as the file keeps it when this build can't read it (LibraryService.Trash saves it for its Undo), else null
    public static LibIndex.Entry? KeptEntry(Dictionary<string, LibMeta> idx, string key) =>
        idx is LibIndex li && li.Unread.TryGetValue(key, out var e) ? e : null;

    // Put a kept entry back as it was (a trash's Undo, LibraryService.RestoreAll): written byte for byte, over any entry a
    // writer made for that key meanwhile. Guard: scripts/test-library-facts.sh § 8
    public static void PutKeptEntry(Dictionary<string, LibMeta> idx, string key, LibIndex.Entry entry)
    {
        if (idx is not LibIndex li) return;
        idx.Remove(key);
        li.Unread[key] = entry;
    }

    // LoadIndex for a reader that must not take an index it can't read for an empty one (none yet is empty): it throws.
    // File.Exists (AtomicFile.ReadJson's "none yet") and Directory.Exists also answer false for what sits behind a folder
    // they can't enter: the index is absent only when the nearest folder on its way that can be seen lists no next step.
    // Guard: scripts/test-presets.sh § 2 picked files (a source's index folder that can't be read, a source's folder
    // under one it can't enter)
    // Entry by entry: one entry this build can't read (a field of the wrong type) is left out of the answer and kept as its
    // raw JSON, which SaveIndex writes back byte for byte; it never takes the whole index down with it.
    // Guard: scripts/test-library-facts.sh § 8
    public static Dictionary<string, LibMeta> ReadIndex(string source)
    {
        var path = IndexPath(source);
        if (!File.Exists(path)) ThrowIfUnreachable(path);
        // Undefined = no file (none yet: an empty index); a file holding `null` is no object, set aside like any other
        // (Guard: scripts/test-library-facts.sh § 9)
        JsonElement root;
        try { root = AtomicFile.ReadJson<JsonElement>(path); }
        catch (JsonException e) { throw new IndexNotJsonException(path, e.Message); }
        var idx = new LibIndex();
        if (root.ValueKind == JsonValueKind.Undefined) { NoteUnread(source, idx); return idx; }
        if (root.ValueKind != JsonValueKind.Object)
            throw new IndexNotJsonException(path, $"its top level is {root.ValueKind.ToString().ToLowerInvariant()}, not an object");
        foreach (var e in root.EnumerateObject())
        {
            try
            {
                idx[e.Name] = e.Value.Deserialize<LibMeta>(_json) ?? throw new JsonException("the entry is null", "$", null, null);
                idx.Unread.Remove(e.Name);
            }
            catch (Exception x)
            {
                idx.Remove(e.Name);
                idx.Unread[e.Name] = new(e.Value.GetRawText(), FieldOf(x));
            }
        }
        NoteUnread(source, idx);
        return idx;
    }

    // the field an entry's read stopped at ("addedAt", "sceneLoudness.<fp>.live.seconds"), from the serializer's path
    private static string FieldOf(Exception x) =>
        x is JsonException { Path: { } p } && p.TrimStart('$').TrimStart('.') is { Length: > 0 } f ? f : "the entry itself";

    // Every source's unread entries as its last read found them: one log line the first time an entry (or a changed one)
    // turns up, never one per read (every GetMeta reads the index); feature health lists them (UnreadEntries).
    private static readonly object _unreadLock = new();
    private static readonly Dictionary<string, Dictionary<string, LibIndex.Entry>> _unread = new(StringComparer.Ordinal);
    private static void NoteUnread(string source, LibIndex idx)
    {
        lock (_unreadLock)
        {
            _unread.TryGetValue(source, out var before);
            foreach (var (key, e) in idx.Unread)
                if (before == null || !before.TryGetValue(key, out var b) || b != e)
                    Console.WriteLine($"library: {source}/index.json: entry \"{key}\" skipped: its \"{e.Field}\" isn't what this build reads; "
                        + "the item shows without its saved details, and the entry stays in the file as it is");
            if (idx.Unread.Count == 0) _unread.Remove(source);
            else _unread[source] = new(idx.Unread, StringComparer.Ordinal);
            _notJson.Remove(source);
            _unreadable.Remove(source);
        }
    }

    // Sources whose index.json the last read couldn't read at all (an IO error, no permission; once per why: one log
    // line, never one per read or refused write); a read that works again clears it.
    private static readonly Dictionary<string, string> _unreadable = new(StringComparer.Ordinal);
    private static void NoteUnreadable(string source, string why)
    {
        lock (_unreadLock)
        {
            if (_unreadable.TryGetValue(source, out var before) && before == why) return;
            _unreadable[source] = why;
            Console.WriteLine($"library: {source}/index.json can't be read ({why}): its items show without their saved details, "
                + "and nothing is written to it until it can be read");
        }
    }
    public static List<string> UnreadableIndexes() { lock (_unreadLock) return _unreadable.Keys.Order(StringComparer.Ordinal).ToList(); }

    // Sources whose index.json a read found not JSON and no write has set aside yet (once per why: one log line).
    private static readonly Dictionary<string, string> _notJson = new(StringComparer.Ordinal);
    private static void NoteNotJson(string source, string why)
    {
        lock (_unreadLock)
        {
            _unread.Remove(source);
            _unreadable.Remove(source);
            if (_notJson.TryGetValue(source, out var before) && before == why) return;
            _notJson[source] = why;
            Console.WriteLine($"library: {source}/index.json isn't JSON ({why}); its items show without their saved details "
                + "until the next change sets the file aside");
        }
    }

    // Feature health's view of the index files: sources whose index.json isn't JSON (in place), and the files a write set
    // aside ("imported/index.json.bad-…"), which stay until the user deletes them or puts one back fixed.
    public static List<string> NotJsonIndexes() { lock (_unreadLock) return _notJson.Keys.Order(StringComparer.Ordinal).ToList(); }
    public static List<string> SetAsideIndexes()
    {
        var list = new List<string>();
        foreach (var s in Sources)
            try { list.AddRange(Directory.EnumerateFiles(SourceDir(s), "index.json.bad-*").Select(f => $"{s}/{Path.GetFileName(f)}").Order(StringComparer.Ordinal)); }
            catch { } // no folder yet, or one it can't list: nothing set aside it can name
        return list;
    }

    // The set-aside files' full paths, for a reader that must see every one (SceneFiles.Release keeps the picks they name):
    // a source folder that isn't there has none; one it can't list throws.
    public static List<string> SetAsideIndexPaths()
    {
        var list = new List<string>();
        foreach (var s in Sources)
            if (Directory.Exists(SourceDir(s))) list.AddRange(Directory.GetFiles(SourceDir(s), "index.json.bad-*"));
        return list;
    }

    // (source, key, field) of every index entry this process's last read of its source couldn't read
    public static List<(string Source, string Key, string Field)> UnreadEntries()
    {
        lock (_unreadLock)
            return _unread.OrderBy(s => s.Key, StringComparer.Ordinal)
                .SelectMany(s => s.Value.OrderBy(e => e.Key, StringComparer.Ordinal).Select(e => (s.Key, e.Key, e.Value.Field))).ToList();
    }

    // The index's JSON: an unread entry goes back byte for byte as the file had it (never dropped, rewritten or
    // normalised: a newer build's field, or a value a hand edit got wrong, survives this build's writes), and wins over
    // an entry a writer made for the same key meanwhile (one it took for missing), whose change is left out.
    // Guard: scripts/test-library-facts.sh § 8
    private static string Serialize(string source, Dictionary<string, LibMeta> idx)
    {
        if (idx is not LibIndex { Unread.Count: > 0 } li) return JsonSerializer.Serialize(idx, _json);
        using var ms = new MemoryStream();
        using (var w = new Utf8JsonWriter(ms, new JsonWriterOptions { Indented = true }))
        {
            w.WriteStartObject();
            foreach (var (key, m) in idx)
            {
                if (li.Unread.ContainsKey(key))
                {
                    Console.WriteLine($"library: {source}/index.json: entry \"{key}\" kept as it is: this write's change to it is left out");
                    continue;
                }
                w.WritePropertyName(key);
                JsonSerializer.Serialize(w, m, _json);
            }
            foreach (var (key, e) in li.Unread)
            {
                w.WritePropertyName(key);
                w.WriteRawValue(e.Raw, skipInputValidation: true);
            }
            w.WriteEndObject();
        }
        return Encoding.UTF8.GetString(ms.ToArray());
    }

    // Listing a folder it can't read throws on its own; one listed with the next step in it that can't be reached throws here.
    private static void ThrowIfUnreachable(string path)
    {
        var child = path;
        for (var dir = Path.GetDirectoryName(path); dir != null; child = dir, dir = Path.GetDirectoryName(dir))
        {
            if (!Directory.Exists(dir)) continue;
            if (System.Linq.Enumerable.Any(Directory.EnumerateFileSystemEntries(dir, Path.GetFileName(child))))
                throw new UnauthorizedAccessException($"{path} can't be read");
            return;
        }
    }

    // Private: every write is a read-modify-write under `_lock` (SetMeta / Remove / UpdateIndex). A caller that
    // LoadIndex-es, works, then SaveIndex-es its copy outside it writes over an override saved meanwhile
    // (Guard: matrix race:indexLostUpdate — 2–3 of 40 slider saves reverted by trash/undo cycles of another item).
    // False: the file couldn't be written (a full disk, a read-only folder) and is as it was.
    private static bool SaveIndex(string source, Dictionary<string, LibMeta> idx)
    {
        bool saved = true;
        try { AtomicFile.WriteAllText(IndexPath(source), Serialize(source, idx)); }
        catch { saved = false; }
        if (idx is LibIndex li) NoteUnread(source, li); // an entry this write dropped (DropEntry) leaves feature health
        _scoped?.Remove(source);
        Saved?.Invoke(source);
        return saved;
    }

    // After every index write of this process (the source's name), under the index lock: a listener only notes it (a
    // timer kick), never reads or writes the library here. Every way an item comes, goes or changes form writes an index.
    public static event Action<string>? Saved;

    // Read-modify-write a whole source's index under the same lock as SetMeta; `mutate` returns whether to save.
    // Reentrant (Monitor), so a writer touching two indexes can nest them and save in the order it needs.
    // False = refused: the index couldn't be read (LoadForWrite), `mutate` never ran and nothing was written (the log and
    // feature health say why); a caller whose next step relies on the write (LibraryService.Trash) stops there.
    public static bool UpdateIndex(string source, Func<Dictionary<string, LibMeta>, bool> mutate) => UpdateIndex(source, mutate, out _);

    // `written`: the change is in the file. False when the update was refused, `mutate` had nothing to save, or the write
    // failed, for a caller that deletes the only other copy of what it wrote (LibraryService.RestoreAll).
    // Guard: scripts/test-item-actions.sh § undo fails
    public static bool UpdateIndex(string source, Func<Dictionary<string, LibMeta>, bool> mutate, out bool written)
    {
        written = false;
        lock (_lock)
        {
            using var _ = FileLock.Hold(IndexPath(source)); // and every other liascape process (`liascape restore`'s WE sync)
            var idx = LoadForWrite(source);
            if (idx == null) return false;
            if (mutate(idx)) written = SaveIndex(source, idx);
            return true;
        }
    }

    // mediaPath (library/<source>/<key>/<file>…) → (source, key). Null if outside the library / malformed.
    public static (string Source, string Key)? Locate(string mediaPath)
    {
        try
        {
            // a `..` segment: the lexical check below can't see where it lands after a symlink (workshop items are links
            // into Steam's folders) — a library path never has one, so a request that does (Delete, Trash) touches nothing
            if (Array.IndexOf(mediaPath.Split(Path.DirectorySeparatorChar), "..") >= 0) return null;
            var full = Path.GetFullPath(mediaPath);
            var root = Path.GetFullPath(Root) + Path.DirectorySeparatorChar;
            if (!full.StartsWith(root, StringComparison.Ordinal)) return null;
            var parts = full.Substring(root.Length).Split(Path.DirectorySeparatorChar, StringSplitOptions.RemoveEmptyEntries);
            return parts.Length >= 2 ? (parts[0], parts[1]) : null;
        }
        catch { return null; }
    }

    // The library has the item: its folder, or a link to one that is away (an unplugged drive)
    public static bool Holds(string mediaPath) =>
        Locate(mediaPath) is { } loc && ItemDir(loc) is var d && (Directory.Exists(d) || LibraryService.IsSymlink(d));

    // The source's items can't be told from deleted ones: it has no index, and it is a link of its own or no other source
    // has one either (the library is on a drive that isn't mounted: a dead link, or the empty folder it mounts on). A source
    // that never had an index beside ones that do isn't away. Guard: player-selftest OutboxDrainAssertions
    private static bool Away(string source) =>
        !File.Exists(IndexPath(source)) && (LibraryService.IsSymlink(SourceDir(source)) || !Sources.Any(s => File.Exists(IndexPath(s))));

    // What happened at `at` happened to an earlier item of this name: this one's folder, or link, was made after it. The
    // time is the folder's or link's own birth: a copy, an import and an update keep or change the write times, and a
    // link's target is Steam's or the user's. AddedAt stands for it where the library made the files of the same item again
    // (LibraryService.KeepOwnCopy). A filesystem that keeps no birth times: never.
    // Guard: player-selftest OutboxDrainAssertions
    public static bool MadeAfter(string mediaPath, LibMeta? m, DateTimeOffset at) =>
        Locate(mediaPath) is { } loc
        && (m?.AddedAt * 1000 ?? Liascape.Web.LibraryFactsOps.BornMs(ItemDir(loc))) > at.ToUnixTimeMilliseconds();

    public static string ItemDir((string Source, string Key) item) => Path.Combine(SourceDir(item.Source), item.Key);

    // "Clear library" emptied the source's folder (LibraryService.DeleteAll): its index stays, empty, so what was there reads as
    // deleted after a restart too, not as away (Removed). An item that couldn't be deleted keeps its entry. With none left, the
    // index is started afresh whatever it held, and the files set aside from it go too.
    // Guard: scripts/test-item-actions.sh § clear library, after a restart
    public static void ClearIndex(string source)
    {
        lock (_lock)
        {
            using var _ = FileLock.Hold(IndexPath(source));
            bool left = true;
            try
            {
                var rest = Directory.GetFileSystemEntries(SourceDir(source));
                left = rest.Any(e => !IsIndexFile(e) && (Directory.Exists(e) || LibraryService.IsSymlink(e)));
                if (!left)
                    foreach (var f in rest.Where(e => IsIndexFile(e) && Path.GetFileName(e) is not ("index.json" or "index.json.lock"))) File.Delete(f);
            }
            catch (Exception e) { Console.WriteLine($"library: clear: {source}: {e.Message}"); }
            if (!left) { SaveIndex(source, new LibIndex()); return; }
            if (LoadForWrite(source) is not { } idx) return;
            var keys = idx.Keys.ToList();
            if (idx is LibIndex li) keys.AddRange(li.Unread.Keys);
            var gone = keys.Where(k => ItemDir((source, k)) is var d && !Directory.Exists(d) && !File.Exists(d) && !LibraryService.IsSymlink(d)).ToList();
            foreach (var key in gone) DropEntry(idx, key);
            if (gone.Count > 0) SaveIndex(source, idx);
        }
    }

    // the index's own files in a source's folder: it, its lock, one set aside (.bad-…), a write's temp file (AtomicFile)
    public static bool IsIndexFile(string path) =>
        Path.GetFileName(path).TrimStart('.').StartsWith("index.json", StringComparison.Ordinal) && !Directory.Exists(path);

    // Which of these were deleted from the library: no folder, no link and no index entry left, in a source whose index can be
    // read. What is only away isn't one: an item on another drive keeps its link here, a library on one leaves no index to
    // read. Guard: scripts/test-item-actions.sh § the bar, after a restart
    public static HashSet<string> Removed(IEnumerable<string> paths)
    {
        var gone = new HashSet<string>(StringComparer.Ordinal);
        var read = new Dictionary<string, Dictionary<string, LibMeta>?>();
        foreach (var p in paths)
        {
            if (Locate(p) is not { } loc || !Sources.Contains(loc.Source)) continue;
            var dir = ItemDir(loc);
            if (Directory.Exists(dir) || File.Exists(dir) || LibraryService.IsSymlink(dir)) continue;
            if (!read.TryGetValue(loc.Source, out var idx))
            {
                try { idx = File.Exists(IndexPath(loc.Source)) ? ReadIndex(loc.Source) : null; } catch { idx = null; }
                read[loc.Source] = idx;
            }
            if (idx != null && !idx.ContainsKey(loc.Key) && KeptEntry(idx, loc.Key) == null) gone.Add(p);
        }
        return gone;
    }

    public static LibMeta? GetMeta(string mediaPath)
    {
        var loc = Locate(mediaPath);
        if (loc == null) return null;
        var src = loc.Value.Source;
        if (_scoped == null) return LoadIndex(src).GetValueOrDefault(loc.Value.Key);
        if (!_scoped.TryGetValue(src, out var idx))
        {
            try { _scoped[src] = idx = ReadIndex(src); }
            catch (IndexNotJsonException e) { NoteNotJson(src, e.Why); return null; } // never kept: the next item asks again
            catch (Exception e) { NoteUnreadable(src, e.Message); return null; }
        }
        return idx.GetValueOrDefault(loc.Value.Key);
    }

    // One pass over many items (a playlist's program items: LiascapePlayerProgram.BuildItems) reads each source's index
    // once: inside a ReadScope every GetMeta on this thread takes the copy the scope read first (its metas are for reading
    // only), and this thread's own writes drop it. Outside one every read is fresh (other processes write the index).
    // Parsing the whole index again for every field of every item holds a 300-item Play for seconds before its switch goes out.
    // Guard: scripts/test-settings-latency.sh § Play of the whole library
    [ThreadStatic] private static Dictionary<string, Dictionary<string, LibMeta>>? _scoped;
    public static IDisposable ReadScope()
    {
        if (_scoped != null) return NestedScope.Instance; // the outer scope holds the reads
        _scoped = new(StringComparer.Ordinal);
        return new OuterScope();
    }
    private sealed class OuterScope : IDisposable { public void Dispose() => _scoped = null; }
    private sealed class NestedScope : IDisposable { public static readonly NestedScope Instance = new(); public void Dispose() { } }

    // Read-modify-write the item's index entry under a lock. Creates the entry if missing. False = nothing saved: the
    // index couldn't be read or written (a full disk), the library is away, or the item's entry is kept as it is; an item
    // that's gone saves nothing either. Guard: scripts/test-library-facts.sh § 8, § 10
    public static bool SetMeta(string mediaPath, Action<LibMeta> mutate) => SetMeta(mediaPath, m => { mutate(m); return true; }, out bool lost) && !lost;

    // `change` answers whether it changed the entry: only then is the file written. `lost`: the item may be there and the
    // change is not in its index (it couldn't be read, the write failed, the library is away), for a caller whose fact comes
    // from somewhere it can be asked for again (the player's outbox). An item that is really gone loses nothing; nor is a
    // kept entry's change `lost`, as asking again never saves it, but the answer is false.
    // Guard: player-selftest OutboxDrainAssertions
    public static bool SetMeta(string mediaPath, Func<LibMeta, bool> change, out bool lost)
    {
        lost = false;
        var loc = Locate(mediaPath);
        if (loc == null) return true;
        lock (_lock)
        {
            // before the lock, which makes the folder it is in: nothing is put where the user's drive goes
            if (!Holds(mediaPath) && Away(loc.Value.Source)) { lost = true; return true; }
            using var _ = FileLock.Hold(IndexPath(loc.Value.Source));
            var idx = LoadForWrite(loc.Value.Source);
            if (idx == null) { lost = true; return false; }
            if (idx is LibIndex li && li.Unread.ContainsKey(loc.Value.Key))
            {
                // its entry can't be read: a change on top of it would be a new entry over the one the file keeps
                Console.WriteLine($"library: {loc.Value.Source}/index.json: entry \"{loc.Value.Key}\" kept as it is: a change to it isn't saved");
                return false;
            }
            if (!idx.TryGetValue(loc.Value.Key, out var m))
            {
                // an item that's gone (trashed, deleted) gets no entry: a save landing after its trash (the modal's
                // persist 250 ms after release, an "item"-mode volume key) left a ghost a later item with that key
                // inherited (matrix race:saveAfterTrash); Undo restores its trashed entry anyway
                if (!Holds(mediaPath)) return true;
                m = new LibMeta(); idx[loc.Value.Key] = m;
            }
            if (change(m)) lost = !SaveIndex(loc.Value.Source, idx);
            return true;
        }
    }

    public static void Remove(string mediaPath)
    {
        var loc = Locate(mediaPath);
        if (loc == null) return;
        lock (_lock)
        {
            using var _ = FileLock.Hold(IndexPath(loc.Value.Source));
            var idx = LoadForWrite(loc.Value.Source);
            if (idx != null && DropEntry(idx, loc.Value.Key)) SaveIndex(loc.Value.Source, idx);
        }
    }
}
