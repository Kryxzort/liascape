using System;
using System.Collections.Generic;
using System.IO;
using System.Linq;
using System.Text.Json;
using System.Threading;

namespace Liascape.Helpers;

// A state file the user made that can't be read (a hand edit's typo, one a power cut left empty): the next save sets it aside
// whole as `<file>.bad-<time>`, never written over with the defaults a reader took for it, and feature health names it while it
// is there. What is said of it is the kind of fault and its line, never a word of the file: it can hold private values, and a
// JsonException's message quotes it. Guard: scripts/test-cross-process.sh § damaged settings, § nothing told
public static class DamagedFile
{
    // the file couldn't be set aside: the save is refused, the file as it was
    public sealed class KeptException(string message, Exception? inner = null) : IOException(message, inner);

    // the file's content (null when there is none), or why it can't be read
    public static (T? Value, string? Fault) Read<T>(string path) where T : class
    {
        try { return AtomicFile.ReadJson<T>(path) is { } v ? (v, null) : (null, File.Exists(path) ? "it holds nothing" : null); }
        catch (Exception e) { return (null, FaultOf(path, e)); }
    }

    // The same for a save, under the file's lock: a file somebody else writes in place (an editor) reads as torn until they are
    // done, so it counts as damaged only once it has been left alone for a second.
    public static (T? Value, string? Fault) ReadToWrite<T>(string path) where T : class
    {
        for (int n = 0; ; n++)
        {
            var read = Read<T>(path);
            if (read.Fault == null || n >= 40) return read;
            try { if ((DateTime.UtcNow - File.GetLastWriteTimeUtc(path)).TotalSeconds is < 0 or > 1) return read; }
            catch { return read; }
            Thread.Sleep(50);
        }
    }

    public static string FaultOf(string path, Exception e)
    {
        if (e is IOException or UnauthorizedAccessException) return "it can't be opened";
        try
        {
            var text = File.ReadAllText(path);
            if (string.IsNullOrWhiteSpace(text)) return "it's empty";
            using var _ = JsonDocument.Parse(text);
            return "a value of the wrong kind" + Line(e);
        }
        catch (JsonException bad) { return "not valid JSON" + Line(bad); }
        catch { return "it can't be opened"; }
    }
    private static string Line(Exception e) => e is JsonException { LineNumber: { } n } ? $" at line {n + 1}" : "";

    // Moves the damaged file aside, whole. Called once the fresh one is written and only waits to be renamed in (AtomicFile's
    // `before`): a disk that can't take the fresh one leaves the damaged one where it is, so failed saves make no pile of them.
    // `lockOf`: what the caller holds the lock of; without it the file could be another process's fresh one by now.
    // `ownerOnly`: 0600 from before the move, whatever a hand edit left it.
    public static void SetAside(string path, string fault, string lockOf, bool ownerOnly = false)
    {
        var name = Path.GetFileName(path);
        if (!FileLock.Taken(lockOf)) throw new KeptException($"{name} can't be read ({fault}) and another Liascape process is using it: nothing saved");
        var bad = $"{path}.bad-{DateTime.UtcNow:yyyyMMdd'T'HHmmss'Z'}";
        var aside = bad;
        for (int n = 2; File.Exists(aside); n++) aside = $"{bad}-{n}";
        try
        {
#pragma warning disable CA1416 // Unix file modes: this backend is Linux-only
            // somebody else's file (written with sudo) keeps its rights: only its owner may change them
            if (ownerOnly) try { File.SetUnixFileMode(path, UnixFileMode.UserRead | UnixFileMode.UserWrite); } catch (UnauthorizedAccessException) { }
#pragma warning restore CA1416
            File.Move(path, aside);
        }
        catch (Exception e) when (e is IOException or UnauthorizedAccessException)
        { throw new KeptException($"{name} can't be read ({fault}) and couldn't be set aside ({e.Message}): nothing saved", e); }
        Console.Error.WriteLine($"{name} can't be read ({fault}); set aside as {Path.GetFileName(aside)}, and a fresh one started");
    }

    // the files set aside in `dir` whose name (`settings.json`) passes `of`, until the user deletes them
    public static List<string> Aside(string dir, Func<string, bool> of)
    {
        try
        {
            return Directory.EnumerateFiles(dir, "*.json.bad-*").Select(f => Path.GetFileName(f))
                .Where(f => of(f[..f.LastIndexOf(".bad-", StringComparison.Ordinal)])).Order(StringComparer.Ordinal).ToList();
        }
        catch { return []; } // no folder yet: nothing set aside
    }
}
