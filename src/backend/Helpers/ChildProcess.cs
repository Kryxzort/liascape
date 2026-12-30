using System;
using System.Collections.Generic;
using System.ComponentModel;
using System.Diagnostics;
using System.Threading;
using System.Threading.Tasks;

namespace Liascape.Helpers;

// A command-line tool run to its end and read (ffmpeg, ffprobe): what each caller needs from a short-lived child, kept in
// one place so no caller forgets a part of it. Its arguments go as a list (.claude/rules/backend/api.md § Security), its
// stdin is closed (a tool that asks never waits on us), both pipes are read whole while it runs (a chatty child blocks on
// a full pipe), and one that outlives `limit` or the caller's token is killed with its children and reaped, so it never
// holds its caller's lock or lingers as a zombie. A child the tool leaves running after its own exit is no longer its
// child (nothing finds it to kill), but it can't hold the caller past `limit` by keeping a pipe open either.
// None outlives this process's stop: a child goes on when its parent exits, for good when its file never answers (a FIFO
// nothing writes to), so StopAll ends every one still running.
// Guard: scraper-selftest "child process: …", scripts/test-item-actions.sh § import (ffmpeg conversion and thumbnails),
// scripts/test-library-facts.sh (ffprobe), scripts/test-backend-stop.sh "probe" (the stop)
public static class ChildProcess
{
    // Exit: the tool's exit code; null when it couldn't start (not installed) or ran out of `limit`. Out / Err: what it
    // printed ("" when Exit is null).
    public sealed record Result(int? Exit, string Out, string Err)
    {
        public bool Ok => Exit == 0;
        public static readonly Result None = new(null, "", "");
    }

    private static readonly HashSet<Process> _running = new();
    private static volatile bool _stopped;
    // StopAll ran: a tool's failure from here on may be the stop's doing, and says nothing about its file
    public static bool Stopped => _stopped;

    // A tool its caller reads itself (ClipStore.Encode: its priority), ended by StopAll like RunAsync's; Ended(p) before it is
    // disposed. null once StopAll ran; started under the lock, so StopAll can't miss one starting at that moment.
    internal static Process? Start(ProcessStartInfo start)
    {
        lock (_running)
        {
            if (_stopped) return null;
            var p = Process.Start(start);
            if (p != null) _running.Add(p);
            return p;
        }
    }
    internal static void Ended(Process p) { lock (_running) _running.Remove(p); }

    // This process stops (ClipStore.StopAll: serve's stop, a previews worker's): every tool goes with its children, and none
    // starts after it.
    internal static void StopAll()
    {
        lock (_running)
        {
            _stopped = true;
            foreach (var p in _running) try { p.Kill(entireProcessTree: true); } catch { }
        }
    }

    // Cancelling `ct` kills the tool too, then throws OperationCanceledException. So does StopAll: a caller must not take
    // the stop for the tool's word on its file.
    public static async Task<Result> RunAsync(string tool, IEnumerable<string> args, TimeSpan limit, CancellationToken ct = default)
    {
        var start = new ProcessStartInfo(tool)
        {
            RedirectStandardInput = true,
            RedirectStandardOutput = true,
            RedirectStandardError = true,
        };
        foreach (var a in args) start.ArgumentList.Add(a);
        Process? child;
        try { child = Start(start); }
        catch (Win32Exception) { return Result.None; }
        if (child == null) throw new OperationCanceledException($"{tool} not started: Liascape is stopping");
        using (child)
        try
        {
            child.StandardInput.Close();
            using var deadline = CancellationTokenSource.CreateLinkedTokenSource(ct);
            deadline.CancelAfter(limit);
            Task<string> output = child.StandardOutput.ReadToEndAsync(deadline.Token);
            Task<string> errors = child.StandardError.ReadToEndAsync(deadline.Token);
            try
            {
                await child.WaitForExitAsync(deadline.Token);
                // a pipe ends only once every process holding it has closed it: a child the tool left running keeps it
                // open past the tool's exit, so the reads answer to the same limit
                var result = new Result(child.ExitCode, await output, await errors);
                if (!result.Ok && _stopped) throw new OperationCanceledException($"{tool} stopped: Liascape is stopping");
                return result;
            }
            catch (OperationCanceledException) when (deadline.IsCancellationRequested)
            {
                // InvalidOperationException: it exited meanwhile
                try { child.Kill(entireProcessTree: true); } catch (Exception e) when (e is InvalidOperationException or Win32Exception) { }
                await child.WaitForExitAsync(CancellationToken.None);
                // the reads are cancelled by now; let them finish before the pipes are disposed under them
                try { await Task.WhenAll(output, errors); } catch (OperationCanceledException) { }
                ct.ThrowIfCancellationRequested();
                return Result.None;
            }
        }
        finally { Ended(child); }
    }
}
