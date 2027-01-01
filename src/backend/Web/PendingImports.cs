using System;
using System.Collections.Generic;
using System.IO;
using System.Linq;
using System.Text;
using System.Text.Json;
using Liascape.Helpers;

namespace Liascape.Web;

// The folder imports still to do, on disk, so one the app's quit, a crash or a power cut stops goes on at the next start with
// the files it hadn't reached (FolderImportOps). One file per import in <data>/imports/, which only `serve` writes: its first
// line is what the user asked for (Want), written and synced to the disk before the request is answered; after it one short
// line per step, appended, so an import of thousands never rewrites its list. The file goes when its import ends.
//   try <n>      item n (its place in Paths; Paths.Count = the presets' bases) is being looked at and imported
//   state <n> <sig>   …the file as it was found (FolderScanner.Found.Sig)
//   key <n> [key, source]   …it goes to imported/<key>
//   in <source>  …its files and its index entry are in the library, its card picture is still to make: gone from the index
//                after that, the user deleted it, and it never comes back (Deleted)
//   done <n>     it landed        had <n>   the library had it already
//   failed <n>   it didn't come in: tried again after a restart, since failures are told only when the import ends
//   quit         the app was closed while an item was being imported
// A watched folder's own pass (Want.Pass) keeps one such file too, for the deaths alone: its next pass finds by itself what is
// left. It names no item up front and is written from the first one the pass imports, or looks into while scanning; it is not
// synced (a killed backend's writes are kept) and goes when the pass ends, so a pass that finds nothing new writes nothing.
//   at <n> [path, state]   a pass's `try`, item n named by it: a file changed since is another item, with no deaths
//   looked       the scan is done with what it looked into
// The last lines can be missing after a power cut, never the first. A file whose `done` is missing is found again by its source
// in the library's index. A `try` nothing follows is a run that died there: after GiveUpAfter of them the item is left out and
// told as failed, so one that brings the backend down doesn't do so at every start.
// Guard: scripts/test-folder-import.sh § cut off
public static class PendingImports
{
    public sealed record Want(List<string> Paths, bool Copy, string? Watch, List<string> Skip, List<string> Roots, bool Pass = false);

    private const int GiveUpAfter = 3;
    private static string Folder => Path.Combine(AppDirs.Data, "imports");
    private static readonly object Gate = new();   // every batch's state and file, and the stop
    private static bool _stopping;
    private static Batch? _running;
    private static List<Batch> _left = [];
    private static readonly Dictionary<string, Batch> _passes = new(StringComparer.Ordinal);   // by watched folder: a pass's that hasn't ended
    private static readonly Dictionary<string, string> _looked = new(StringComparer.Ordinal);  // what passes looked into and lived, as it was
    private static List<string> _stages = [];

    public static bool Stopping { get { lock (Gate) return _stopping; } }

    // The app closes: no import starts another item, and the one being imported isn't taken for a crash.
    public static void Stop()
    {
        lock (Gate) { if (_stopping) return; _stopping = true; _running?.Write("quit"); }
    }

    // Before the API answers: what the last run left. Only the items it was cut off in are looked at (their half-made folders
    // must not list as wallpapers); everything else waits for TakeLeft.
    public static void Load()
    {
        _stages = ImportService.LeftStages();
        if (!Directory.Exists(Folder)) return;
        string[] files;
        try { files = Directory.GetFiles(Folder); }
        catch (Exception e) when (e is IOException or UnauthorizedAccessException)
        { Console.WriteLine($"import: {Folder} can't be read, the imports in it don't go on: {e.Message}"); return; }
        foreach (var file in files.Order(StringComparer.Ordinal))
            try
            {
                if (Batch.Read(file) is { } b) { if (b.Want is { Pass: true, Watch: { } root }) _passes[root] = b; else _left.Add(b); }
                else File.Delete(file);   // cut off while it was written: its request was never answered
            }
            catch (Exception e) { Console.WriteLine($"import: {file} can't be read, its import doesn't go on: {e.Message}"); }
        foreach (var (key, source) in _left.Concat(_passes.Values).SelectMany(b => b.CutAt).ToList())
            try { ImportService.Mend(key, source); }
            catch (Exception e) { Console.WriteLine($"import: {key}, cut off by the last stop: {e.Message}"); }
    }

    // the imports to go on with, once; the staging folders the last run left go too
    public static List<Batch> TakeLeft()
    {
        foreach (var s in _stages) LibraryService.TryDeleteDir(s);
        _stages = [];
        var left = _left;
        _left = [];
        return left;
    }

    public static Batch Add(Want want)
    {
        var b = new Batch(want);
        b.Create("a restart would drop what is left of it");
        return b;
    }

    // a watched folder's pass: the last one's when that was cut off
    public static Batch Pass(string root)
    {
        lock (Gate) return _passes.TryGetValue(root, out var b) ? b : _passes[root] = new Batch(new([], false, root, [], [], Pass: true));
    }
    // the folder is no longer watched
    public static void DropPass(string root) { lock (Gate) if (_passes.TryGetValue(root, out var b)) b.Drop(); }

    public sealed class Batch(Want want) : FolderScanner.ILooks, ImportService.ITold
    {
        public Want Want => want;
        private readonly Dictionary<string, int> _at = want.Paths.Select((p, i) => (p, i)).ToDictionary(x => x.p, x => x.i, StringComparer.Ordinal);
        private string? _file;
        private FileStream? _log;
        private bool _unsaved;

        // what the lines say (Apply), an earlier run's and this one's
        private readonly HashSet<int> _done = [], _had = [];
        private readonly HashSet<string> _in = new(StringComparer.Ordinal);    // sources, a preset's base too
        private readonly Dictionary<int, int> _died = [];                     // `try`s nothing followed
        private readonly Dictionary<int, string> _state = [];
        private readonly Dictionary<int, (string Key, string Source)?> _open = [];   // tried, not ended
        private int _now = -1;                                                // the item being imported

        private HashSet<int> _cut = [], _landed = [];                         // as this run found them
        private readonly HashSet<int> _ended = [];                            // in this run or before

        internal void Create(string costs)
        {
            try
            {
                Directory.CreateDirectory(Folder);
                string file = Path.Combine(Folder, $"{DateTime.UtcNow.Ticks:D19}-{Guid.NewGuid().ToString("N")[..8]}");
                // straight to its name and synced: the sync covers a new file's name, not a rename that follows it
                var fs = new FileStream(file, FileMode.CreateNew, FileAccess.Write, FileShare.Read);
                try { fs.Write(Encoding.UTF8.GetBytes(JsonSerializer.Serialize(want) + "\n")); fs.Flush(flushToDisk: !want.Pass); }
                catch { try { fs.Dispose(); } catch (IOException) { } File.Delete(file); throw; }
                (_file, _log) = (file, fs);
            }
            catch (Exception e) when (e is IOException or UnauthorizedAccessException)
            { _unsaved = true; Console.WriteLine($"import: not saved, {costs}: {e.Message}"); }
        }

        internal static Batch? Read(string file)
        {
            var bytes = File.ReadAllBytes(file);
            int end = Array.LastIndexOf(bytes, (byte)'\n') + 1;   // a last line cut short says nothing
            if (end == 0) return null;
            var lines = Encoding.UTF8.GetString(bytes, 0, end).Split('\n', StringSplitOptions.RemoveEmptyEntries);
            var b = new Batch(JsonSerializer.Deserialize<Want>(lines[0]) ?? throw new JsonException("no import in it"));
            foreach (var line in lines.Skip(1)) b.Apply(line);
            b._now = -1;
            b._cut = [.. b._open.Keys];
            b._landed = [.. b._done];
            b._ended.UnionWith(b._done.Concat(b._had).Where(n => n < b.Want.Paths.Count));
            b._file = file;
            b._log = new FileStream(file, FileMode.Open, FileAccess.Write, FileShare.Read);
            b._log.SetLength(end);
            b._log.Seek(0, SeekOrigin.End);
            return b;
        }

        private void Apply(string line)
        {
            if (line.StartsWith("in ", StringComparison.Ordinal))
            {
                try { if (JsonSerializer.Deserialize<string>(line[3..]) is { } source) _in.Add(source); } catch (JsonException) { }
                return;
            }
            var w = line.Split(' ', 3);
            if (w[0] is "quit" or "looked") { Closed(); return; }
            if (w.Length < 2 || !int.TryParse(w[1], out int n) || n < 0 || n > want.Paths.Count) return;
            switch (w[0])
            {
                case "at" when w.Length == 3:
                    try
                    {
                        if (JsonSerializer.Deserialize<string[]>(w[2]) is not [var path, var state]) break;
                        if (n == want.Paths.Count) want.Paths.Add(path);
                        _at[path] = _at[As(path, state)] = n;
                        goto case "try";
                    }
                    catch (JsonException) { }
                    break;
                case "try": _now = n; _died[n] = _died.GetValueOrDefault(n) + 1; _open.TryAdd(n, null); break;
                case "state" when w.Length == 3: _state[n] = w[2]; break;
                case "key" when w.Length == 3:
                    try { if (JsonSerializer.Deserialize<string[]>(w[2]) is [var key, var source]) _open[n] = (key, source); } catch (JsonException) { }
                    break;
                case "done" or "had" or "failed":
                    if (_now == n) Closed();
                    _open.Remove(n);
                    if (w[0] == "done") _done.Add(n); else if (w[0] == "had") _had.Add(n);
                    break;
            }
        }
        private void Closed() { if (_now >= 0) _died[_now]--; _now = -1; }

        internal void Write(string line)
        {
            Apply(line);
            if (_log == null) return;
            try { _log.Write(Encoding.UTF8.GetBytes(line + "\n")); _log.Flush(); }
            catch (Exception e) when (e is IOException or UnauthorizedAccessException)
            {
                Console.WriteLine($"import: its progress isn't saved any more: {e.Message}");
                try { _log.Dispose(); } catch (IOException) { }
                _log = null;
            }
        }

        // where the items the last run was cut off in were going
        internal IEnumerable<(string Key, string Source)> CutAt => _open.Values.OfType<(string, string)>();

        public int Ended { get { lock (Gate) return _ended.Count; } }
        public List<string> Left { get { lock (Gate) return want.Paths.Where((_, i) => !_ended.Contains(i)).ToList(); } }
        // what an earlier run landed (its playlist, its presets' bases are still to do: they come after the last item)
        public List<string> LandedBefore => want.Paths.Where((_, i) => _landed.Contains(i)).ToList();
        // every path that came in, in this run or before, the presets' bases too
        public List<string> CameIn { get { lock (Gate) return _in.Select(s => s[FolderScanner.ImportPrefix.Length..]).ToList(); } }
        // it came in and isn't in the library now: the user deleted it, maybe while its card picture was made. The index as it is
        // now. An entry alone (LibraryStore.Held) says so too, but for the item the last run was cut off in: importing it again
        // may have been cut between taking the old files away and placing the new.
        public bool Deleted(string path)
        {
            string source = FolderScanner.ImportPrefix + path;
            bool cut;
            lock (Gate)
            {
                if (!_in.Contains(source)) return false;
                cut = _at.TryGetValue(path, out int n) && _cut.Contains(n);
            }
            return !(cut ? LibraryStore.LoadIndex(LibraryStore.Imported) : LibraryStore.Held(LibraryStore.Imported)).Any(e => e.Value.SourceUrl == source);
        }
        // the last run stopped in the middle of it
        public bool WasCut(string path) => _cut.Contains(_at[path]);

        public bool GivenUp(string path) => GivenUp(_at[path]);
        private bool GivenUp(int n) { lock (Gate) return _died.GetValueOrDefault(n) >= GiveUpAfter; }

        // false: the app is closing, nothing more starts
        public bool Try(string path) => Try(_at[path]);
        private bool Try(int n) { lock (Gate) { if (_stopping) return false; _running = this; Write($"try {n}"); return true; } }
        // a pass's presets find their bases among what it imported: nothing of its own to count
        public bool TryBases() => want.Pass ? !Stopping : !GivenUp(want.Paths.Count) && Try(want.Paths.Count);
        public void BasesDone() { if (!want.Pass) lock (Gate) Write($"done {want.Paths.Count}"); }

        // ---- a pass's items: each a path as it is now (`state`) ----

        private static string As(string path, string state) => $"{path}\0{state}";
        public bool GivenUp(string path, string state) { lock (Gate) return _at.TryGetValue(As(path, state), out int n) && GivenUp(n); }
        // the last run stopped in the middle of importing it: what the index already names may lack its card picture
        public bool WasCut(string path, string state) { lock (Gate) return _at.TryGetValue(As(path, state), out int n) && _cut.Contains(n); }
        // false: the app is closing, nothing more starts
        public bool Try(string path, string state)
        {
            lock (Gate)
            {
                if (_stopping) return false;
                if (_file == null && !_unsaved) Create("a file that stops Liascape would be tried again at every start");
                _running = this;
                Write($"at {_at.GetValueOrDefault(As(path, state), want.Paths.Count)} {JsonSerializer.Serialize(new[] { path, state })}");
                return true;
            }
        }

        // The scan is about to look into `path` (FolderScanner.ILooks). One the backend died looking into three times is left out,
        // told, and left alone until its state changes; one this run looked into as it is isn't written down again.
        private const string Look = "look:";   // no Found.Sig: what an import died of says nothing about looking
        public List<ImportFailures.Failure> LookedInVain { get; } = [];
        public bool Start(string path, string state)
        {
            state = Look + state;
            if (ImportFailures.Hopeless(path, state)) return false;
            if (GivenUp(path, state)) { LookedInVain.Add(ImportFailures.Stopped(path, state)); return false; }
            lock (Gate)
            {
                if (_stopping) return false;
                if (_looked.TryGetValue(path, out var was) && was == state) return true;
                _looked[path] = state;
                return Try(path, state);
            }
        }
        public void End() { lock (Gate) if (_now >= 0) Write("looked"); }

        // The file as it was last found, null when looking at it never ended: a watched folder leaves one that was given up alone
        // until it changes (ImportFailures.Hopeless), and looking again for its state could be what the backend dies of.
        public void Found(string path, string state) { lock (Gate) Write($"state {_at[path]} {state}"); }
        public string? StateOf(string path) { lock (Gate) return _state.GetValueOrDefault(_at[path]); }

        public void Placing(string key, string source)
        { lock (Gate) if (_now >= 0) Write($"key {_now} {JsonSerializer.Serialize(new[] { key, source })}"); }

        public void In(string source) { lock (Gate) Write($"in {JsonSerializer.Serialize(source)}"); }

        public void Done(string path) => End(path, "done");
        public void Had(string path) => End(path, "had");
        public void Failed(string path) => End(path, "failed");
        private void End(string path, string how) { lock (Gate) { _ended.Add(_at[path]); Write($"{how} {_at[path]}"); } }
        public void LeaveOut(string path) { lock (Gate) _ended.Add(_at[path]); }

        // the import ended and its failures are told
        public void Drop()
        {
            lock (Gate)
            {
                if (_running == this) _running = null;
                if (want is { Pass: true, Watch: { } root } && _passes.GetValueOrDefault(root) == this) _passes.Remove(root);
                try { _log?.Dispose(); if (_file != null) File.Delete(_file); }
                catch (Exception e) when (e is IOException or UnauthorizedAccessException) { Console.WriteLine($"import: {_file} not removed: {e.Message}"); }
                _log = null; _file = null;
            }
        }
    }
}
