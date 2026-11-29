using System;
using System.Collections.Generic;
using System.IO;
using System.Linq;
using System.Text.Json;
using System.Text.Json.Serialization;
using System.Threading.Tasks;

namespace Liascape.Helpers;

// The wallpapers that played lately, newest first (the tray's Recent menu): `recent.json` in the data dir, `{paths}`.
// Noted on every switch this backend or the CLI makes and on every switch the player's rotation starts while a backend
// listens (`transition.started`); never the rotation's switches made while no backend runs. Each note is computed from
// what's saved, inside the process's lock and the cross-process FileLock, and written atomically; a file that doesn't
// parse is started again. Guard: scripts/test-tray.sh § recent
public static class RecentWallpapers
{
    public const int Max = 10;
    private static readonly object Gate = new();
    public static string FilePath => Path.Combine(AppDirs.Data, "recent.json");

    private sealed class State
    {
        [JsonPropertyName("paths")] public List<string> Paths { get; set; } = [];
    }

    public static List<string> Load()
    {
        lock (Gate)
        {
            try { return AtomicFile.ReadJson<State>(FilePath)?.Paths ?? []; }
            catch { return []; }
        }
    }

    // off the caller's thread: a switch and the player's event thread never wait on the file. One after another, in the
    // order they were asked (two switches in a row must not swap).
    public static void NoteSoon(string? path)
    {
        if (string.IsNullOrEmpty(path)) return;
        lock (TailGate) _tail = _tail.ContinueWith(_ => Note(path), TaskScheduler.Default);
    }
    private static readonly object TailGate = new();
    private static Task _tail = Task.CompletedTask;

    public static void Note(string path)
    {
        lock (Gate)
        {
            try
            {
                using var _ = FileLock.Hold(FilePath);
                List<string> paths;
                try { paths = AtomicFile.ReadJson<State>(FilePath)?.Paths ?? []; }
                catch { paths = []; }
                if (paths.Count > 0 && paths[0] == path) return; // a switch and its own transition.started name it twice
                paths.Remove(path);
                paths.Insert(0, path);
                AtomicFile.WriteAllText(FilePath, JsonSerializer.Serialize(new State { Paths = paths.Take(Max).ToList() }));
            }
            catch (Exception e) { Console.Error.WriteLine($"recent: couldn't note a wallpaper ({e.Message})"); }
        }
    }
}
