using System;
using System.Collections.Generic;
using System.IO;
using System.Linq;
using System.Text.Json;
using System.Text.Json.Serialization;

namespace Liascape.Helpers;

// The playlist keys that changed (`playlist-moves.json` in the data dir, oldest first): what the player is told so that a
// renamed playlist's resume point follows it (LiascapePlayerProgram.SendMoves → `program.rekey`). The player owns the points,
// so a rename made while it isn't running, or lost with a crash before it wrote one, waits here: every player process gets
// the whole log and passes over the moves it applied before, by `Seq`. PlaylistService's own old → new names can't stand in:
// they live in one process, and forget a name that is saved again. Guard: scripts/test-saved-playlists.sh § moves
public static class PlaylistMoves
{
    // as many as the player keeps points (its RESUME_MAX_KEYS)
    public const int Max = 50;

    // `Seq` rises over the whole log, and over one that was deleted: the clock's ms, or the last one + 1
    public sealed record Move([property: JsonPropertyName("seq")] long Seq, [property: JsonPropertyName("from")] string From,
        [property: JsonPropertyName("to")] string To);

    private static readonly object Gate = new();
    public static string FilePath => Path.Combine(AppDirs.Data, "playlist-moves.json");

    // none when the file can't be read: a point left behind is no reason to fail a rename or a Play
    public static List<Move> Read()
    {
        try { return AtomicFile.ReadJson<List<Move>>(FilePath) ?? []; }
        catch (Exception e) when (e is JsonException or IOException or UnauthorizedAccessException) { return []; }
    }

    public static void Add(string from, string to)
    {
        lock (Gate)
        {
            using var _ = FileLock.Hold(FilePath); // and every other liascape process
            var log = Read();
            long seq = Math.Max(DateTimeOffset.UtcNow.ToUnixTimeMilliseconds(), log.Count > 0 ? log[^1].Seq + 1 : 1);
            log.Add(new Move(seq, from, to));
            AtomicFile.WriteAllText(FilePath, JsonSerializer.Serialize(log.TakeLast(Max)));
        }
    }
}
