using System;
using System.Collections.Generic;
using System.IO;
using System.Linq;
using System.Text.Json;
using System.Text.RegularExpressions;
using Liascape.Models;

namespace Liascape.Helpers;

// The deleted saved playlists on disk (`library/.trash/pl-<8 hex>/playlist.json`, the saved file itself, + `deleted.json`, what the
// delete knew of it: PlaylistService.Trash) as a list, for the one that also shows the deleted wallpapers (LibraryTrash).
// AppOps.RestoreTrashed puts one back. Nothing here deletes a playlist. Guard: scripts/test-saved-playlists.sh § trash
public static partial class TrashedPlaylists
{
    // `Blocked`: why it can't come back now, null when it can
    [Liascape.Web.ApiShape] public sealed record Row(string Batch, string Name, int Count, DateTime DeletedAt, string? Blocked);

    // `Name`: the one it was saved under. `Bars`: the playlist bars saved as it ("all" or a screen's id) and what was on each
    public sealed record Deleted(string Name, DateTime DeletedAt, Dictionary<string, List<string>> Bars);

    [GeneratedRegex(@"^pl-[0-9a-f]{8}\z")] private static partial Regex BatchName();
    private const string PlaylistFile = "playlist.json", RecordFile = "deleted.json", Unnamed = "Unnamed playlist";
    private const string Unreadable = "Its file can't be read, so it can't be brought back.";

    public static string NewBatch() => "pl-" + Guid.NewGuid().ToString("N")[..8];
    public static string BatchDir(string batch) => Path.Combine(LibraryService.TrashPath, batch);
    public static string FileIn(string batchDir) => Path.GetFullPath(Path.Combine(batchDir, PlaylistFile));

    // A request names the folder a delete made, never a path
    public static bool Valid(string? batch) => batch != null && BatchName().IsMatch(batch);

    // before the playlist's file moves in beside it: one that can't be written keeps the playlist where it is
    internal static void Write(string batchDir, Deleted d) => AtomicFile.WriteAllText(Path.Combine(batchDir, RecordFile), JsonSerializer.Serialize(d));

    private static T? Parse<T>(string file) where T : class
    {
        try { return JsonSerializer.Deserialize<T>(File.ReadAllText(file)); }
        catch (Exception e) when (e is JsonException or IOException or UnauthorizedAccessException) { return null; }
    }

    // One in the trash with the bars that were saved as it, null when none is there (any more). One with no record that can be
    // read goes by the name its own file holds and by its folder's time, and names no bar.
    public static (Row Row, Dictionary<string, List<string>> Bars)? Look(string batch)
    {
        var dir = BatchDir(batch);
        if (!Directory.Exists(dir) || LibraryService.IsSymlink(dir)) return null; // a link could lead anywhere
        try { if (!Directory.GetFiles(dir).Select(Path.GetFileName).Contains(PlaylistFile)) return null; }
        catch (DirectoryNotFoundException) { return null; } // restored meanwhile
        catch (Exception e) when (e is IOException or UnauthorizedAccessException)
        {
            Console.WriteLine($"playlists: trash: {dir} can't be read: {e.Message}");
            return (new(batch, Unnamed, 0, Directory.GetLastWriteTimeUtc(dir), Unreadable), []);
        }
        var file = Parse<CustomPlaylist>(FileIn(dir));
        var record = Parse<Deleted>(Path.Combine(dir, RecordFile));
        var name = new[] { record?.Name, file?.Name }.FirstOrDefault(n => !string.IsNullOrWhiteSpace(n));
        // a file with no name of its own comes back under the one PlaylistService saves such a playlist by
        name = name != null || file != null ? PlaylistService.SavedAs(name ?? "") : Unnamed;
        return (new(batch, name, file?.VideoPaths?.Count ?? 0, record?.DeletedAt ?? Directory.GetLastWriteTimeUtc(dir),
            file == null ? Unreadable : PlaylistService.StoredName(name) != null
                ? $"Another playlist is called \"{name}\" now. This one can come back once that one is renamed or deleted." : null), record?.Bars ?? []);
    }

    // The newest first. It throws when there is a trash that can't be read: that is no empty one.
    public static List<Row> List() => !Directory.Exists(LibraryService.TrashPath) && !File.Exists(LibraryService.TrashPath) ? []
        : Directory.GetDirectories(LibraryService.TrashPath).Select(d => Path.GetFileName(d)).Where(Valid).Select(Look).OfType<(Row Row, Dictionary<string, List<string>>)>()
            .Select(p => p.Row).OrderByDescending(r => r.DeletedAt).ThenBy(r => r.Name, StringComparer.OrdinalIgnoreCase).ToList();

    // The folder of one that is back, with its record. One that still holds a playlist, or anything else, stays as it is.
    internal static void DropEmpty(string batchDir)
    {
        try
        {
            if (Directory.GetFileSystemEntries(batchDir).Any(f => Path.GetFileName(f) != RecordFile)) return;
            File.Delete(Path.Combine(batchDir, RecordFile));
            Directory.Delete(batchDir);
        }
        catch (Exception e) when (e is IOException or UnauthorizedAccessException) { }
    }
}
