using System;
using System.IO;
using System.Linq;
using System.Text.Json;
using Liascape.Models;
using Liascape.Player;

namespace Liascape.Helpers;

// `screens.json` in the config dir: every screen Liascape has seen and how it uses it (`Models/ScreenSetup.cs`). The
// backend's screen sync, the API and the CLI read and write it concurrently, so every write is a field-level `Update`
// (the in-process lock, then the cross-process FileLock, then an atomic write) computed from what is saved; a file that
// doesn't parse reads as no screens and is never written over (.claude/rules/backend/state-files.md).
public static class ScreensService
{
    public static string FilePath => Path.Combine(AppDirs.Config, "screens.json");

    private static readonly object Gate = new();
    private static readonly JsonSerializerOptions Indented = new() { WriteIndented = true };

    // the saved file; missing = the defaults; a file that doesn't parse throws (a writer must not replace it)
    private static ScreensFile Read(string path)
    {
        // a bare `null` parses but holds no screens: as unreadable as a truncated file
        var f = AtomicFile.ReadJson<ScreensFile>(path)
            ?? (File.Exists(path) ? throw new InvalidDataException("not a screens object") : new ScreensFile());
        Normalize(f);
        return f;
    }

    // for a reader: an unreadable file reads as no screens, logged; it stays as it is on disk
    public static ScreensFile Load()
    {
        lock (Gate)
        {
            try { return Read(FilePath); }
            catch (Exception e)
            {
                Console.Error.WriteLine($"screens: {FilePath} unreadable ({e.Message}) — every screen follows All");
                return new ScreensFile();
            }
        }
    }

    // A read-modify-write of the saved file: set only what you own in `mutate`, computed from the copy it gets. → the saved
    // copy. Throws when the file on disk doesn't parse (nothing is written).
    public static ScreensFile Update(Action<ScreensFile> mutate) => Update(FilePath, mutate);

    // the same on `path` (the selftest's private file)
    internal static ScreensFile Update(string path, Action<ScreensFile> mutate)
    {
        lock (Gate)
        {
            using var _ = FileLock.Hold(path); // and every other liascape process (the CLI)
            var f = Read(path);
            var before = File.Exists(path) ? JsonSerializer.Serialize(f, Indented) : null;
            mutate(f);
            Normalize(f);
            // a sync that found everything as saved writes nothing (it runs on every output event)
            var after = JsonSerializer.Serialize(f, Indented);
            if (after == before) return f;
            Directory.CreateDirectory(Path.GetDirectoryName(path)!);
            AtomicFile.WriteAllText(path, after);
            return f;
        }
    }

    // Bounds and known values: an unknown rule reads as its default, a value out of range as its nearest bound.
    public static void Normalize(ScreensFile f)
    {
        f.Screens ??= [];
        f.Screens.RemoveAll(s => s == null || string.IsNullOrEmpty(s.Id));
        if (f.Keybinds is not ("all" or "focused" or "picked")) f.Keybinds = "all";
        if (f.SpanFit is not (null or "fill" or "fit" or "stretch")) f.SpanFit = null;
        if (string.IsNullOrEmpty(f.Picked) || (f.Picked != "all" && f.Screens.All(s => s.Id != f.Picked))) f.Picked = "all";
        if (f.NextId < 1) f.NextId = 1;
        foreach (var s in f.Screens)
        {
            s.Name ??= ""; s.Make ??= ""; s.Model ??= ""; s.Serial ??= ""; s.Connector ??= "";
            if (s.Fit is not (null or "fill" or "fit")) s.Fit = null;
            if (s.Volume is { } v) s.Volume = Math.Clamp(v, 0, 100);
            if (s.Speed is { } sp) s.Speed = double.IsFinite(sp) ? Math.Clamp(sp, 0.1, 4) : null;
            if (s.FpsCap is { } fc) s.FpsCap = Math.Clamp(fc, 0, 480);
            if (s.SceneFps is { } sf) s.SceneFps = Math.Clamp(sf, 0, 480);
        }
        f.SoundFrom = ScreenRules.SoundOrder(f.SoundFrom, ScreenIdentity.InOrder(f.Screens));
    }
}
