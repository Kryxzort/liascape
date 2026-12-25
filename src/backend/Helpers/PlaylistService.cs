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
// settings. Guard: matrix race:playlistSaveLoad.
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

    // never throws: the bar follows what plays, and a play doesn't fail on it
    public static void SaveState(string target, CustomPlaylist playlist)
    {
        try { Write(StatePath(target), playlist); }
        catch { }
    }

    public static CustomPlaylist? LoadCurrentState() => LoadState("all");

    public static void SaveCurrentState(CustomPlaylist playlist) => SaveState("all", playlist);

    // the saved playlists' names, A to Z whatever the case
    public static List<string> ListNames() => !Directory.Exists(SavedFolder) ? []
        : Directory.EnumerateFiles(SavedFolder, "*.json").Select(Path.GetFileNameWithoutExtension).OfType<string>()
            .Where((n) => n.Length > 0).Order(StringComparer.OrdinalIgnoreCase).ToList();

    public static void Save(string name, CustomPlaylist playlist)
    {
        lock (_edit)
        {
            Write(SavedFile(name), playlist);
            _renamed.Remove(Path.GetFileNameWithoutExtension(SavedFile(name))); // this name is a playlist of its own again
        }
    }

    public static CustomPlaylist? Load(string name) => Read(SavedFile(name));

    // ---- delete, rename and the Undo of a delete (AppOps.DeletePlaylist / RenamePlaylist / Undo) ----
    // One at a time in this process: a rename's clash check and its move, a save, a delete and an Undo never interleave.
    private static readonly object _edit = new();
    // a renamed playlist's earlier names → the one it has now, for a pick named from a list read before the rename (the quick
    // switcher's open list, the tray's menu). Guard: scripts/test-saved-playlists.sh § switcher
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
        {
            var at = name;
            for (int i = 0; i < 32; i++)
            {
                if (StoredName(at) is { } stored) return stored;
                if (!_renamed.TryGetValue(LibraryService.SanitizeName(at), out var next)) return null;
                at = next;
            }
            return null;
        }
    }

    // Moves the saved playlist into `trashDir` (the library's trash: purged at start and close, like a trashed item) — never
    // deleted, so an Undo brings it back as it was. → its stored name and the file it is kept in, null when none is saved under it.
    public static (string Name, string File)? Trash(string name, string trashDir)
    {
        lock (_edit)
        {
            if (StoredName(name) is not { } stored) return null;
            Directory.CreateDirectory(trashDir);
            var kept = Path.Combine(trashDir, "playlist.json");
            File.Move(SavedFile(name), kept);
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
            Directory.CreateDirectory(SavedFolder);
            if (StoredName(name) == null && TryMove(keptFile, SavedFile(name))) return Path.GetFileNameWithoutExtension(SavedFile(name));
            for (int n = 2; ; n++)
            {
                var free = $"{name} ({n})";
                if (StoredName(free) == null && WriteNew(SavedFile(free), Renamed(File.ReadAllText(keptFile), free)))
                {
                    File.Delete(keptFile);
                    return Path.GetFileNameWithoutExtension(SavedFile(free));
                }
            }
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
            if (StoredName(name) is not { } from) return RenameOutcome.Missing;
            string src = SavedFile(name), dst = SavedFile(newName);
            stored = Path.GetFileNameWithoutExtension(dst);
            if (src == dst) return RenameOutcome.Renamed;
            if (!WriteNew(dst, Renamed(File.ReadAllText(src), stored))) return RenameOutcome.Taken;
            File.Delete(src);
            _renamed.Remove(stored); // a name saved again isn't the old playlist's any more
            _renamed[from] = stored;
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

    // The rotation as every save stores it (PlaylistSettings.NormalizeRotation), in the caller's copy too: a playlist play
    // applies it live from that copy.
    private static void Write(string file, CustomPlaylist playlist)
    {
        playlist.Settings?.NormalizeRotation();
        Directory.CreateDirectory(Path.GetDirectoryName(file)!);
        AtomicFile.WriteAllText(file, JsonSerializer.Serialize(playlist, Indented));
    }
}
