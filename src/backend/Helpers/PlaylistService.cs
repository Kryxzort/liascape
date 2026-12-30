using System;
using System.Collections.Generic;
using System.IO;
using System.Linq;
using System.Text.Json;
using System.Text.Json.Nodes;
using Liascape.Models;

namespace Liascape.Helpers;

// The playlist bar (playlist_state.json in the config folder: its items, settings and the name it was saved under) and the
// playlists saved by name (one <name>.json each in the data folder's playlists/). Written atomically and read with a
// retried parse (AtomicFile): a read landing mid-save got nothing, and the page showed an empty bar with the default
// settings. Guard: matrix race:playlistSaveLoad. A file that can't be read is an empty bar, or no playlist, to a reader; the
// next save of it sets it aside whole (DamagedFile). Guard: scripts/test-cross-process.sh § damaged bars
public static class PlaylistService
{
    private static string BarFile => Path.Combine(AppDirs.Config, "playlist_state.json");
    private static string SavedFolder => Path.Combine(AppDirs.Data, "playlists");
    private static readonly JsonSerializerOptions Indented = new() { WriteIndented = true };

    // All's bar is playlist_state.json; a screen's own bar (its own playlist) playlist_state.<screen id>.json beside it
    public static string StatePath(string target) =>
        target == "all" ? BarFile : Path.Combine(AppDirs.Config, $"playlist_state.{LibraryService.SanitizeName(target)}.json");

    // null: no bar saved yet, or one that can't be read
    public static CustomPlaylist? LoadState(string target) => Read(StatePath(target));

    public static CustomPlaylist? LoadCurrentState() => LoadState("all");

    // One bar change at a time, in this process (`_bars`) and across them (its file's lock, held inside): what a bar is
    // changed from is what it holds as it is written. `_edit` may be taken inside `_bars`, never the other way round.
    // Guard: scripts/test-saved-playlists.sh § races
    private static readonly object _bars = new();

    // `change` makes the bar's new content from what is saved (null: leave it as it is) → before and after. A name renamed or
    // deleted since the caller read it is saved as what it is now (NameNow), so no page's late save brings the old one back.
    // The write doesn't throw: the bar follows what plays, and a play doesn't fail on it. Only over a damaged bar that can't be
    // set aside is it refused (DamagedFile.KeptException).
    public static (CustomPlaylist? Was, CustomPlaylist? Now) UpdateState(string target, Func<CustomPlaylist?, CustomPlaylist?> change)
    {
        lock (_bars)
        {
            using var _ = FileLock.Hold(StatePath(target));
            var (was, fault) = DamagedFile.ReadToWrite<CustomPlaylist>(StatePath(target));
            var now = change(was);
            if (now == null) return (was, null);
            now.Name = NameNow(now.Name);
            try { Write(StatePath(target), now, fault); }
            catch (Exception e) when (e is not DamagedFile.KeptException) { }
            return (was, now);
        }
    }

    // Sets a saved bar's Name and nothing else of its file, when the name it has as it is written passes `when`: an edit saved
    // meanwhile stays, and so does the name of another playlist loaded meanwhile. → whether it was set
    // `holds`: and what is on the bar then passes it too
    public static bool NameState(string target, Func<string?, bool> when, string? name, Func<List<string?>, bool>? holds = null)
    {
        var file = StatePath(target);
        if (!File.Exists(file)) return false;
        lock (_bars)
        {
            using var _ = FileLock.Hold(file);
            try
            {
                if (AtomicFile.ReadJson<JsonObject>(file) is not { } bar) return false;
                var was = (string?)bar["Name"];
                if (was == name || !when(was) || holds?.Invoke((bar["VideoPaths"] as JsonArray ?? []).Select(p => (string?)p).ToList()) == false) return false;
                bar["Name"] = name;
                AtomicFile.WriteAllText(file, bar.ToJsonString(Indented));
                return true;
            }
            catch (Exception e) when (e is JsonException or IOException or UnauthorizedAccessException or InvalidOperationException or FormatException) { return false; }
        }
    }

    // the saved playlists' names, A to Z whatever the case
    public static List<string> ListNames() => !Directory.Exists(SavedFolder) ? []
        : Directory.EnumerateFiles(SavedFolder, "*.json").Select(Path.GetFileNameWithoutExtension).OfType<string>()
            .Where((n) => n.Length > 0).Order(StringComparer.OrdinalIgnoreCase).ToList();

    public static void Save(string name, CustomPlaylist playlist)
    {
        lock (_edit)
        {
            using var _ = HoldSaved();
            Write(SavedFile(name), playlist, DamagedFile.ReadToWrite<CustomPlaylist>(SavedFile(name)).Fault, SavedFolder);
            _renamed.Remove(Path.GetFileNameWithoutExtension(SavedFile(name))); // this name is a playlist of its own again
        }
    }

    public static CustomPlaylist? Load(string name) => Read(SavedFile(name));

    // ---- delete, rename and the Undo of a delete (AppOps.DeletePlaylist / RenamePlaylist / Undo) ----
    // One at a time, in this process (`_edit`) and across them (HoldSaved, inside it): a rename's read and its delete of the
    // old file, a save, a delete and an Undo never interleave. Guard: scripts/test-saved-playlists.sh § races
    private static readonly object _edit = new();
    private static IDisposable HoldSaved() => FileLock.Hold(SavedFolder); // playlists.lock, beside the folder: never listed
    // a renamed playlist's every earlier name → the one it has now, for a pick named from a list read before the rename (the
    // quick switcher's open list, the tray's menu) and a bar saved with it. A deleted one's names, its own too, → the file the
    // trash keeps it in (absolute: no name holds a "/"), which its Undo turns into the name it is back under. Every entry is
    // redirected at each step, never followed as a chain: a new playlist saved under a name between would end one.
    // Guard: scripts/test-saved-playlists.sh § switcher
    private static readonly Dictionary<string, string> _renamed = new();

    // the name `name` is saved and listed under (its file's), or null when no playlist is saved under it (an empty name is no
    // playlist's: SavedFile's "playlist" is only for a save)
    public static string? StoredName(string name) => LibraryService.SanitizeName(name).Length > 0 && File.Exists(SavedFile(name))
        ? Path.GetFileNameWithoutExtension(SavedFile(name)) : null;

    // whether two names name one saved playlist (a name holds what a file name can, so "a/b" is "ab"); an empty one names none
    public static bool SameSaved(string? a, string? b) =>
        !string.IsNullOrWhiteSpace(a) && !string.IsNullOrWhiteSpace(b) && SavedFile(a) == SavedFile(b);

    // what `name` is called now: itself while it is saved, else the name a rename since gave it (null: none, it was deleted)
    public static string? Resolve(string name)
    {
        lock (_edit)
            return StoredName(name) ?? (_renamed.TryGetValue(LibraryService.SanitizeName(name), out var now) && !IsKept(now) ? StoredName(now) : null);
    }

    private static bool IsKept(string now) => Path.IsPathRooted(now);

    // The name a bar is saved with: a renamed playlist's new one, none for a deleted one. Any other stays, saved or not.
    // Guard: scripts/test-saved-playlists.sh § late
    internal static string? NameNow(string? name)
    {
        if (string.IsNullOrWhiteSpace(name)) return name;
        lock (_edit)
            return StoredName(name) != null || !_renamed.TryGetValue(LibraryService.SanitizeName(name), out var now) ? name : IsKept(now) ? null : now;
    }

    // every name that led to `from`, and `from` itself, leads to `to`, which is a playlist's own name now
    private static void Redirect(string from, string to)
    {
        foreach (var k in _renamed.Where((r) => r.Value == from).Select((r) => r.Key).ToList()) _renamed[k] = to;
        if (!IsKept(from)) _renamed[from] = to;
        _renamed.Remove(to);
    }

    // Moves the saved playlist into `trashDir` (a folder of its own in the library's trash), never deleted: an Undo, or the
    // trash's list after a restart (TrashedPlaylists), brings it back as it was. `bars`: the playlist bars saved as it, for that
    // list. → its stored name and the file it is kept in, null when none is saved under it.
    public static (string Name, string File)? Trash(string name, string trashDir, Dictionary<string, List<string>> bars)
    {
        lock (_edit)
        {
            using var _ = HoldSaved();
            if (StoredName(name) is not { } stored) return null;
            Directory.CreateDirectory(trashDir);
            var kept = TrashedPlaylists.FileIn(trashDir);
            try
            {
                TrashedPlaylists.Write(trashDir, new(stored, DateTime.UtcNow, bars));
                File.Move(SavedFile(name), kept);
            }
            catch { TrashedPlaylists.DropEmpty(trashDir); throw; }
            Redirect(stored, kept);
            return (stored, kept);
        }
    }

    // A trashed playlist back under `name`, byte for byte, or under the first free "<name> (2)", "<name> (3)"… when that name
    // was saved again since (its own Name field then the new one): never over another playlist. → the name it is back under.
    // Guard: scripts/test-saved-playlists.sh § reused
    public static string Restore(string keptFile, string name)
    {
        lock (_edit)
        {
            using var _ = HoldSaved();
            Directory.CreateDirectory(SavedFolder);
            string Back(string file)
            {
                var now = Path.GetFileNameWithoutExtension(file);
                Redirect(keptFile, now);
                return now;
            }
            if (StoredName(name) == null && TryMove(keptFile, SavedFile(name))) return Back(SavedFile(name));
            for (int n = 2; ; n++)
            {
                var free = $"{name} ({n})";
                if (StoredName(free) == null && WriteNew(SavedFile(free), Renamed(File.ReadAllText(keptFile), free)))
                {
                    File.Delete(keptFile);
                    return Back(SavedFile(free));
                }
            }
        }
    }

    // A trashed playlist back under `name` alone, byte for byte: false, both as they were, when another has that name. For one
    // picked from the trash's list. Guard: scripts/test-saved-playlists.sh § trash
    public static bool RestoreAs(string keptFile, string name)
    {
        lock (_edit)
        {
            using var _ = HoldSaved();
            Directory.CreateDirectory(SavedFolder);
            if (StoredName(name) != null || !TryMove(keptFile, SavedFile(name))) return false;
            Redirect(keptFile, SavedAs(name));
            return true;
        }
    }

    public enum RenameOutcome { Renamed, Missing, Taken, Empty }

    // Renames a saved playlist, atomically: its file is written under the new name (its own Name field the new one, every other
    // field as saved) with no replace, so a name another playlist has (even one saved this moment by another process) refuses
    // it with both untouched; then the old file goes. A crash between leaves both, never neither. `stored`: the name it is
    // saved under now. Guard: scripts/test-saved-playlists.sh § rename
    public static RenameOutcome Rename(string name, string newName, out string stored)
    {
        stored = "";
        if (LibraryService.SanitizeName(newName).Length == 0) return RenameOutcome.Empty;
        lock (_edit)
        {
            using var _ = HoldSaved();
            if (StoredName(name) is not { } from) return RenameOutcome.Missing;
            string src = SavedFile(name), dst = SavedFile(newName);
            stored = Path.GetFileNameWithoutExtension(dst);
            if (src == dst) return RenameOutcome.Renamed;
            if (!WriteNew(dst, Renamed(File.ReadAllText(src), stored))) return RenameOutcome.Taken;
            File.Delete(src);
            Redirect(from, stored);
            return RenameOutcome.Renamed;
        }
    }

    // the saved JSON with its Name field set, the rest as it was; a file that isn't a playlist's JSON moves as it is (its name
    // is its file's, and an Undo of its delete still brings it back)
    private static string Renamed(string json, string name)
    {
        JsonObject? node = null;
        try { node = JsonNode.Parse(json) as JsonObject; } catch (JsonException) { }
        if (node == null) return json;
        node["Name"] = name;
        return node.ToJsonString(Indented);
    }

    // `text` as a new file at `path` (a temp file moved in without replacing): false = a file is there already
    private static bool WriteNew(string path, string text)
    {
        var tmp = Path.Combine(Path.GetDirectoryName(path)!, $".{Path.GetFileName(path)}.{Environment.ProcessId}.{Guid.NewGuid():N}.tmp");
        try
        {
            File.WriteAllText(tmp, text);
            return TryMove(tmp, path);
        }
        finally { try { if (File.Exists(tmp)) File.Delete(tmp); } catch { } }
    }

    // a move that never replaces (.NET links then unlinks on Linux: atomic against a writer that creates `to` meanwhile)
    private static bool TryMove(string from, string to)
    {
        try { File.Move(from, to, overwrite: false); return true; }
        catch (IOException) when (File.Exists(to)) { return false; }
    }

    // a name is a file name: what a file name can't hold is left out, and a name left empty is "playlist"
    public static string SavedAs(string name) => LibraryService.SanitizeName(name) is { Length: > 0 } file ? file : "playlist";
    private static string SavedFile(string name) => Path.Combine(SavedFolder, SavedAs(name) + ".json");

    private static CustomPlaylist? Read(string file)
    {
        try { return AtomicFile.ReadJson<CustomPlaylist>(file); }
        catch { return null; }
    }

    // What feature health says of the bars and the saved playlists that can't be read, or were set aside; null: none
    public static string? DamageReason()
    {
        static bool Bar(string f) => f == "playlist_state.json" || (f.StartsWith("playlist_state.", StringComparison.Ordinal) && f.EndsWith(".json", StringComparison.Ordinal));
        List<string> files = [];
        try { files.AddRange(Directory.EnumerateFiles(AppDirs.Config, "playlist_state*.json").Where(f => Bar(Path.GetFileName(f)))); } catch { }
        try { files.AddRange(Directory.EnumerateFiles(SavedFolder, "*.json")); } catch { }
        var why = files.Order(StringComparer.Ordinal).Select(f => (Name: Path.GetFileName(f), DamagedFile.Read<CustomPlaylist>(f).Fault)).Where(f => f.Fault != null)
            .Select(f => $"{f.Name} can't be read ({f.Fault}), so {(Bar(f.Name) ? "that playlist bar shows empty" : "that playlist doesn't load")}: the next change to it sets the file aside").ToList();
        var aside = DamagedFile.Aside(AppDirs.Config, Bar).Concat(DamagedFile.Aside(SavedFolder, _ => true)).ToList();
        if (aside.Count > 0) why.Add($"a playlist that couldn't be read was set aside as {string.Join(", ", aside)} and a fresh one started: "
            + "fix it and put it back under its name up to \".json\" (with Liascape closed) to get the playlist back, or delete it");
        return why.Count == 0 ? null : string.Join(". ", why);
    }

    // The rotation as every save stores it (PlaylistSettings.NormalizeRotation), in the caller's copy too: a playlist play
    // applies it live from that copy. `fault`: why the file there can't be read (DamagedFile.ReadToWrite), set aside first;
    // `lockOf`: whose lock the caller holds, when it isn't the file's own.
    private static void Write(string file, CustomPlaylist playlist, string? fault, string? lockOf = null)
    {
        playlist.Settings?.NormalizeRotation();
        Directory.CreateDirectory(Path.GetDirectoryName(file)!);
        AtomicFile.WriteAllText(file, JsonSerializer.Serialize(playlist, Indented), fault == null ? null : () => DamagedFile.SetAside(file, fault, lockOf ?? file));
    }
}
