using System;
using System.Collections.Generic;
using System.IO;
using System.Linq;
using System.Security.Cryptography;
using System.Text;
using System.Text.Json;
using System.Text.Json.Serialization;

namespace Liascape.Helpers;

// What a playlist bar was before the edits its player may not have (`playlist-missed.json` in the data dir, by the bar's
// target; no file while nothing waits): the app that took an edit can close before the player is back, and only by this can
// the next one tell the rotation the edit belongs to from any other (PlayerProgram.TakeMissed, which decides; PlayerProgram
// writes it only while no player takes the edit). No time is in it: an entry stays until the player is seen to hold the edit,
// or a Play, a wallpaper in the rotation's place or a stop ends that rotation, in whichever process.
// Guard: scripts/test-saved-playlists.sh § missed
public static class MissedEdits
{
    public const int Max = 16;

    // A list the bar held: its playlist key and its items' identity (only ever compared)
    public sealed record Before([property: JsonPropertyName("key")] string Key, [property: JsonPropertyName("list")] string List);

    // Oldest first. `Taken`: how many of them came before the last edit the player took; the next one is the list it holds
    public sealed record Waiting([property: JsonPropertyName("taken")] int Taken, [property: JsonPropertyName("was")] List<Before> Was);

    private static readonly object Gate = new();
    public static string FilePath => Path.Combine(AppDirs.Data, "playlist-missed.json");

    public static string ListId(IEnumerable<string> paths) =>
        Convert.ToHexString(SHA256.HashData(Encoding.UTF8.GetBytes(string.Join('\0', paths))));

    public static bool Any => File.Exists(FilePath);
    public static Waiting? Of(string target) => Any ? Read().GetValueOrDefault(target) : null;

    // What was written down and then what `mine` adds: oldest first, whoever wrote it → never more than Max
    public static Waiting Merge(Waiting? kept, Waiting mine)
    {
        var was = mine.Was.ToList();
        int taken = mine.Taken;
        if (kept != null)
        {
            was = [.. kept.Was, .. mine.Was.Where(w => !kept.Was.Contains(w))];
            taken = taken == 0 ? kept.Taken : taken < mine.Was.Count ? was.IndexOf(mine.Was[taken]) : was.Count;
        }
        // a long absence: the list the player holds stays, and those from before it (its snapshot may be behind)
        while (was.Count > Max)
            if (was.Count > taken + 2) was.RemoveAt(taken + 1);
            else { was.RemoveAt(0); taken = Math.Max(0, taken - 1); }
        return new(taken, was);
    }

    public static void Keep(string target, Waiting mine) => Change(all =>
    {
        var had = all.GetValueOrDefault(target);
        var now = Merge(had, mine);
        if (had != null && had.Taken == now.Taken && had.Was.SequenceEqual(now.Was)) return false;
        all[target] = now;
        return true;
    });

    // `known`: only these (another process may have added its own since); null = all of the target's, which null makes every one's
    public static void Drop(string? target, IReadOnlyCollection<Before>? known = null)
    {
        if (!Any) return;
        Change(all =>
        {
            if (target == null) { all.Clear(); return true; }
            if (!all.TryGetValue(target, out var had)) return false;
            var left = known == null ? [] : had.Was.Where(w => !known.Contains(w)).ToList();
            if (left.Count == had.Was.Count) return false;
            if (left.Count == 0) all.Remove(target); else all[target] = new(Math.Min(had.Taken, left.Count), left);
            return true;
        });
    }

    // A playlist's key moved (LiascapePlayerProgram.MovePoint): on every bar, met by this process or not
    public static void Rekey(string from, string to)
    {
        if (!Any) return;
        Change(all =>
        {
            bool any = false;
            foreach (var w in all.Values)
                for (int i = 0; i < w.Was.Count; i++) if (w.Was[i].Key == from) { w.Was[i] = w.Was[i] with { Key = to }; any = true; }
            return any;
        });
    }

    // an unreadable file waits for nothing: the next edit writes a new one
    private static Dictionary<string, Waiting> Read()
    {
        try
        {
            return (AtomicFile.ReadJson<Dictionary<string, Waiting?>>(FilePath) ?? [])
                .Where(x => x.Value?.Was is { } was && !was.Contains(null!)).ToDictionary(x => x.Key, x => x.Value!);
        }
        catch (Exception e) when (e is JsonException or IOException or UnauthorizedAccessException) { return []; }
    }

    // Never fails the edit it is about: at worst the rotation keeps its list
    private static void Change(Func<Dictionary<string, Waiting>, bool> change)
    {
        lock (Gate)
            try
            {
                using var _ = FileLock.Hold(FilePath); // and every other liascape process
                var all = Read();
                if (!change(all)) return;
                if (all.Count == 0) File.Delete(FilePath);
                else AtomicFile.WriteAllText(FilePath, JsonSerializer.Serialize(all));
            }
            catch (Exception e) when (e is IOException or UnauthorizedAccessException) { Console.Error.WriteLine($"MissedEdits: {e.Message}"); }
    }
}
