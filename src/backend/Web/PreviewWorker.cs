using System;
using System.Diagnostics;
using System.Globalization;
using System.IO;
using System.Runtime.InteropServices;
using System.Threading;
using System.Threading.Tasks;
using Liascape.Helpers;

namespace Liascape.Web;

// The previews go on being made after Liascape is quit, so the whole library is ready the next time it opens. The
// background queue (ClipStore's worker: the quality sweep, the previews made ahead of their cards) has one owner at a
// time, whoever holds the exclusive flock on `previews.lock`:
//   - `serve`, from its worker's first round (TakeOverAsync). A detached worker left from the last quit is asked to stop
//     first (SIGTERM; its pid file's process checked by its start time, never a recycled pid): it stops its running
//     encode (the half-made file deleted) and every process it started, lets go, and serve's queue goes on from what is
//     on disk; one still running after 10 s is killed with its process group. Nothing finished is made again, and nothing
//     is made by both: serve's worker starts nothing before the lock is its own, however long that takes. Any other
//     process (a CLI command run with no backend) never owns the queue: it makes nothing and stops no worker.
//   - `serve`'s stop (HandOff, ApplicationStopping) ends every encode serve runs, work or none (ClipStore.StopAll: none
//     outlives serve), then starts `previews-worker` when the queue holds work: detached
//     (`setsid`, its own systemd scope when the user manager is known to take one: UserScope.KnownPrefix, never probed
//     here), the whole process at idle priority (nice 19, idle I/O: every ffmpeg it starts inherits both), stdio to
//     previews-worker.log. HandOff only starts it, never waits: the 3 s stop budget stays the backend's own; the worker
//     waits for the lock until serve is gone.
//   - the worker (Run) plans the same queue serve would: a quality change not yet followed (ClipStore.ResumeSweep), every
//     card's missing previews (PreviewBackfill) at the card box the page last reported (its command line), and works it
//     on the same worker with the same holds (a game on screen, a battery, a busy PC); it exits once the queue is empty.
// Guard: scripts/test-preview-backfill.sh case 8; scripts/test-backend-stop.sh.
public static class PreviewWorker
{
    [DllImport("libc", SetLastError = true)] private static extern int kill(int pid, int sig);
    [DllImport("libc", SetLastError = true)] private static extern int getpgid(int pid);
    private static string CacheDir => Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.UserProfile), ".cache", "liascape");
    private static string LockPath => Path.Combine(CacheDir, "previews.lock");
    private static string PidPath => Path.Combine(CacheDir, "previews-worker.pid");
    internal static string LogPath => Path.Combine(CacheDir, "previews-worker.log");
    private static FileStream? _lock;
    private static readonly SemaphoreSlim _taking = new(1, 1);

    // .NET takes an exclusive flock for FileShare.None (non-blocking: a held one throws); the kernel drops it with its holder
    private static FileStream? TryLock()
    {
        try
        {
            Directory.CreateDirectory(CacheDir);
            return new FileStream(LockPath, FileMode.OpenOrCreate, FileAccess.ReadWrite, FileShare.None);
        }
        catch (IOException) { return null; }
        catch (UnauthorizedAccessException) { return null; }
    }

    // ---- serve's side ------------------------------------------------------------------------------------------------------
    // only serve and the detached worker own the queue: a CLI command run with no backend (a download, an import) plans
    // previews too, and must neither make them nor stop a worker that makes them
    private static volatile bool _mayOwn;
    internal static void Claim() => _mayOwn = true;

    // ClipStore's worker, before its first job: true once the queue is this process's (a detached worker has let go), false
    // in a process that never owns it. Nothing is made without the lock: two owners would encode into the same files.
    internal static async Task<bool> TakeOverAsync()
    {
        if (!_mayOwn) return false;
        if (Volatile.Read(ref _lock) != null) return true;
        await _taking.WaitAsync();
        try
        {
            if (_lock != null) return true;
            var sw = Stopwatch.StartNew();
            int? asked = null;
            long nextAsk = 0;
            bool killed = false, said = false;
            while ((_lock = TryLock()) == null)
            {
                // asked again each second: a worker that took the lock a moment ago may not have written its pid yet
                if (sw.ElapsedMilliseconds >= nextAsk)
                {
                    nextAsk += 1000;
                    if (WorkerPid() is int pid)
                    {
                        if (asked != pid) Console.WriteLine($"previews: asking the worker left from the last run (pid {pid}) to stop");
                        asked = pid;
                        // a worker stops within seconds (its encode killed, its children reaped); one that doesn't goes with
                        // every process it started (its own group: setsid), so none of them writes on after serve takes over
                        if (sw.Elapsed > TimeSpan.FromSeconds(10) && !killed)
                        {
                            killed = true;
                            Console.WriteLine($"previews: the worker (pid {pid}) didn't stop: killing it");
                            kill(getpgid(pid) == pid ? -pid : pid, 9);
                        }
                        else kill(pid, 15);
                    }
                }
                if (sw.Elapsed > TimeSpan.FromSeconds(10) && asked == null && !said)
                {
                    said = true;
                    Console.WriteLine("previews: the queue's lock is held by no worker this app started: waiting for it");
                }
                await Task.Delay(100);
            }
            if (asked != null || said) Console.WriteLine($"previews: took the queue over ({sw.ElapsedMilliseconds} ms)");
            return true;
        }
        finally { _taking.Release(); }
    }

    // the worker's own process group (setsid made it the leader): every process it started and still running after the
    // stop's wait (one outside ClipStore.StartEncode, an ffprobe) ends before the worker lets the lock go
    private static void ReapGroup()
    {
        int me = Environment.ProcessId;
        if (getpgid(0) != me) return;
        for (int round = 0; round < 3; round++)
        {
            var left = new System.Collections.Generic.List<int>();
            foreach (var d in Directory.EnumerateDirectories("/proc"))
            {
                if (!int.TryParse(Path.GetFileName(d), NumberStyles.None, CultureInfo.InvariantCulture, out var pid) || pid == me) continue;
                try
                {
                    var stat = File.ReadAllText(Path.Combine(d, "stat"));
                    var f = stat[(stat.LastIndexOf(')') + 2)..].Split(' ');
                    // after the name: state, ppid, pgrp; a zombie has nothing left to write
                    if (f.Length > 2 && f[2] == me.ToString(CultureInfo.InvariantCulture) && f[0] != "Z") left.Add(pid);
                }
                catch { }
            }
            if (left.Count == 0) return;
            if (round < 2) Console.WriteLine($"previews-worker: stopping {left.Count} process(es) it started");
            foreach (var pid in left) kill(pid, round == 0 ? 15 : 9);
            Thread.Sleep(round == 0 ? 1000 : 200);
        }
    }

    // the detached worker's pid while that very process runs (its start time as written), else null
    private static int? WorkerPid()
    {
        try
        {
            var parts = File.ReadAllText(PidPath).Split((char[]?)null, StringSplitOptions.RemoveEmptyEntries);
            if (parts.Length == 2 && int.TryParse(parts[0], NumberStyles.None, CultureInfo.InvariantCulture, out var pid) && StartTime(pid) == parts[1])
                return pid;
        }
        catch { }
        return null;
    }
    // /proc/<pid>/stat's start time (field 22): a pid recycled since never matches
    private static string? StartTime(int pid)
    {
        try
        {
            var stat = File.ReadAllText($"/proc/{pid}/stat");
            int close = stat.LastIndexOf(')');
            var f = stat[(close + 2)..].Split(' ');
            return f.Length > 19 ? f[19] : null;
        }
        catch { return null; }
    }

    // serve stops (ApplicationStopping): the queue's rest goes to a detached worker. Never waits for it.
    public static void HandOff()
    {
        try
        {
            bool queued = ClipStore.HasQueuedWork();
            var box = PreviewBackfill.Box;
            // serve's own encodes stop now, with work to hand off or none (a card's own clip isn't the queue's): none outlives
            // serve, and the worker makes the queue's again once serve is gone. Guard: scripts/test-backend-stop.sh "late".
            ClipStore.StopAll("the app quit");
            if (!queued) return;
            if (Environment.ProcessPath is not { Length: > 0 } exe) { Console.WriteLine("previews: can't go on after the quit (no executable path)"); return; }
            var psi = new ProcessStartInfo("setsid") { UseShellExecute = false };
            foreach (var a in UserScope.KnownPrefix("liascape-previews")) psi.ArgumentList.Add(a);
            psi.ArgumentList.Add("sh");
            psi.ArgumentList.Add("-c");
            psi.ArgumentList.Add("exec \"$0\" \"$@\" </dev/null >>\"$LIASCAPE_WORKER_LOG\" 2>&1");
            foreach (var a in new[] { "nice", "-n", "19", "ionice", "-c3", exe }) psi.ArgumentList.Add(a);
            // under the `dotnet` host (`dotnet liascape-backend.dll`) the dll goes first (SteamClientUgc.ChildStart)
            if (System.Reflection.Assembly.GetEntryAssembly()?.Location is { Length: > 0 } dll
                && !string.Equals(Path.GetFileNameWithoutExtension(dll), Path.GetFileNameWithoutExtension(exe), StringComparison.OrdinalIgnoreCase))
                psi.ArgumentList.Add(dll);
            psi.ArgumentList.Add("previews-worker");
            if (box is { } b) { psi.ArgumentList.Add("--box"); psi.ArgumentList.Add(b.W.ToString(CultureInfo.InvariantCulture)); psi.ArgumentList.Add(b.H.ToString(CultureInfo.InvariantCulture)); }
            Directory.CreateDirectory(CacheDir);
            psi.Environment["LIASCAPE_WORKER_LOG"] = LogPath;
            psi.Environment.Remove("LD_LIBRARY_PATH");
            using var p = Process.Start(psi);
            Console.WriteLine($"previews: the rest goes on after the quit (pid {p?.Id}, log {LogPath})");
        }
        catch (Exception e) { Console.WriteLine($"previews: can't go on after the quit: {e.Message}"); }
    }

    // ---- the detached worker: `liascape-backend previews-worker [--box W H]` -------------------------------------------------
    public static int Run(string[] args)
    {
        Console.WriteLine($"previews-worker: started (pid {Environment.ProcessId})");
        Claim();
        // the serve that started it lets go within its stop; another worker that holds it already does this work
        var sw = Stopwatch.StartNew();
        while ((_lock = TryLock()) == null)
        {
            if (sw.Elapsed > TimeSpan.FromSeconds(30)) { Console.WriteLine("previews-worker: the queue is someone else's: nothing to do"); return 0; }
            Thread.Sleep(200);
        }
        try { AtomicFile.WriteAllText(PidPath, $"{Environment.ProcessId} {StartTime(Environment.ProcessId)}"); }
        catch (Exception e) { Console.WriteLine($"previews-worker: can't write its pid file: {e.Message}"); }
        using var stop = new ManualResetEventSlim();
        using var term = PosixSignalRegistration.Create(PosixSignal.SIGTERM, c => { c.Cancel = true; stop.Set(); });
        using var intr = PosixSignalRegistration.Create(PosixSignal.SIGINT, c => { c.Cancel = true; stop.Set(); });
        try
        {
            int i = Array.IndexOf(args, "--box");
            if (i >= 0 && i + 2 < args.Length && int.TryParse(args[i + 1], NumberStyles.None, CultureInfo.InvariantCulture, out var w)
                && int.TryParse(args[i + 2], NumberStyles.None, CultureInfo.InvariantCulture, out var h))
                PreviewBackfill.SetBox(w, h);
            ClipStore.ResumeSweep();
            PreviewBackfill.Kick("after the quit");
            // empty twice in a row a second apart: a plan or a settle that is about to add work has had its moment
            int empty = 0;
            while (true)
            {
                if (stop.Wait(1000))
                {
                    ClipStore.StopAll("the app took the queue over");
                    // StopAll ended every encode and starts none (ClipStore.StartEncode); a job still on its way out is
                    // waited for, and anything else its group holds is reaped until the job has ended, then once more
                    if (!ClipStore.WaitStopped(TimeSpan.FromSeconds(5)))
                        for (int round = 0; round < 8; round++) { ReapGroup(); if (ClipStore.WaitStopped(TimeSpan.FromMilliseconds(300))) break; }
                    ReapGroup();
                    Console.WriteLine("previews-worker: stopped (the app took the queue over)");
                    return 0;
                }
                empty = ClipStore.IsIdle() ? empty + 1 : 0;
                if (empty >= 2) { Console.WriteLine("previews-worker: the queue is empty: done"); return 0; }
            }
        }
        finally
        {
            try { if (WorkerPid() == Environment.ProcessId) File.Delete(PidPath); } catch { }
        }
    }
}
