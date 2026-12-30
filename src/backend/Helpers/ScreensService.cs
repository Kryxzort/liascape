using System;
using System.Collections.Generic;
using System.IO;
using System.Linq;
using System.Text.Json;
using Liascape.Models;
using Liascape.Player;

namespace Liascape.Helpers;

// `screens.json` in the config dir: every screen Liascape has seen and how it uses it (`Models/ScreenSetup.cs`). The
// backend's screen sync, the API and the CLI read and write it concurrently, so every write is a field-level `Update`
// (the in-process lock, then the cross-process FileLock, then an atomic write) computed from what is saved; a file that
// can't be read is no screens to a reader, and the next change sets it aside whole (DamagedFile): the screens connected now
// are found again by the screen sync, following All. Guard: scripts/test-cross-process.sh § damaged screens
public static class ScreensService
{
    public static string FilePath => Path.Combine(AppDirs.Config, "screens.json");

    private static readonly object Gate = new();
    private static readonly JsonSerializerOptions Indented = new() { WriteIndented = true };

    // for a reader: a file that can't be read is no screens, said once per fault; it stays as it is on disk
    public static ScreensFile Load()
    {
        lock (Gate)
        {
            var (f, fault) = DamagedFile.Read<ScreensFile>(FilePath);
            if (fault != null && fault != _said) Console.Error.WriteLine($"screens: screens.json can't be read ({fault}): every screen follows All");
            _said = fault;
            f ??= new ScreensFile();
            Normalize(f);
            return f;
        }
    }
    private static string? _said;

    // What feature health says of a screens file that can't be read, or was set aside; null: none
    public static string? DamageReason()
    {
        var why = new List<string>();
        if (DamagedFile.Read<ScreensFile>(FilePath).Fault is { } now) why.Add($"screens.json can't be read ({now}), so every screen follows All: the next change to a screen sets the file aside");
        var aside = DamagedFile.Aside(AppDirs.Config, f => f == "screens.json");
        if (aside.Count > 0) why.Add($"a screens.json that couldn't be read was set aside as {string.Join(", ", aside)} and the screens started afresh: "
            + "fix it and put it back as screens.json (with Liascape closed) to get their settings back, or delete it");
        return why.Count == 0 ? null : string.Join(". ", why);
    }

    // A read-modify-write of the saved file: set only what you own in `mutate`, computed from the copy it gets. → the saved
    // copy. Throws when a file that can't be read can't be set aside either (nothing is written).
    public static ScreensFile Update(Action<ScreensFile> mutate) => Update(FilePath, mutate);

    // the same on `path` (the selftest's private file)
    internal static ScreensFile Update(string path, Action<ScreensFile> mutate)
    {
        lock (Gate)
        {
            using var _ = FileLock.Hold(path); // and every other liascape process (the CLI)
            var (saved, fault) = DamagedFile.ReadToWrite<ScreensFile>(path);
            var f = saved ?? new ScreensFile { NextId = fault == null ? 1 : FreeId(path) };
            Normalize(f);
            var before = saved != null || fault != null ? JsonSerializer.Serialize(f, Indented) : null;
            mutate(f);
            Normalize(f);
            // a sync that found everything as saved writes nothing (it runs on every output event)
            var after = JsonSerializer.Serialize(f, Indented);
            if (after == before) return f;
            Directory.CreateDirectory(Path.GetDirectoryName(path)!);
            AtomicFile.WriteAllText(path, after, fault == null ? null : () => DamagedFile.SetAside(path, fault, path));
            return f;
        }
    }

    // The first screen id no playlist bar beside `path` has (playlist_state.s<n>.json): the bars of the screens in a file set
    // aside stay theirs, for when it is put back, and no other screen's
    private static int FreeId(string path) => 1 + Directory.EnumerateFiles(Path.GetDirectoryName(path)!, "playlist_state.s*.json")
        .Select(f => int.TryParse(Path.GetFileName(f)["playlist_state.s".Length..^".json".Length], out var n) ? n : 0).DefaultIfEmpty(0).Max();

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
