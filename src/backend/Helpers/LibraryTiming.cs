using System;
using System.Diagnostics;
using System.IO;
using System.Text;

namespace Liascape.Helpers;

// Where one `GET /library` spent its time: a slow answer logs one line with every step, so it names its own cause.
// Each Mark gives a step the time since the last one, so the steps add up to the total. Made to cost nothing on every
// answer: a clock read per item and no allocation until the line is written.
// Only what runs in the handler counts: a page that waited longer than the line says (or with no line) waited before it,
// in the browser or for a free thread.
// Guard: scripts/test-library-facts.sh § 11
public sealed class LibraryTiming
{
    public enum Step { Indexes, Items, QueueLock, Queue, Settings, SteamRoots, SteamTodo, SteamFolders, Answer }
    private static readonly string[] Names = ["index files", "item folders", "waiting for the unsubscribe queue", "unsubscribe queue",
        "settings", "Steam's library list", "Steam to-do", "Steam's Workshop folders", "writing the answer"];

    // Under the 1.2 s that once kept a page from showing its delete, and over a normal answer: 2000 items take about 0.3 s
    // on a Debug build. The time grows with the library, so one of several thousand items can log lines with nothing held up.
    private const int SlowMs = 500;

    private readonly long _start = Stopwatch.GetTimestamp();
    private readonly long[] _spent = new long[Names.Length];
    private long _last;
    private long _slowest;
    private string? _slowSource, _slowDir;

    public LibraryTiming() => _last = _start;

    // the time since the last mark went to `step`
    public long Mark(Step step)
    {
        long now = Stopwatch.GetTimestamp(), spent = now - _last;
        _last = now;
        _spent[(int)step] += spent;
        return spent;
    }

    // one item's folder was read: the slowest is named (one file on a drive that sleeps holds the whole listing)
    public void Item(string source, string itemDir)
    {
        long spent = Mark(Step.Items);
        if (spent > _slowest) (_slowest, _slowSource, _slowDir) = (spent, source, itemDir);
    }

    // the answer is out (or its page went away): the line, if it was slow
    public void Done()
    {
        Mark(Step.Answer);
        if (Ms(_last - _start) < SlowMs) return;
        var line = new StringBuilder($"/library: {Ms(_last - _start)} ms (");
        for (int i = 0; i < Names.Length; i++)
        {
            if (i > 0) line.Append(", ");
            line.Append($"{Names[i]} {Ms(_spent[i])}");
            if (i == (int)Step.Items && _slowDir != null) line.Append($" [slowest {_slowSource}/{Path.GetFileName(_slowDir)} {Ms(_slowest)}]");
        }
        Console.WriteLine(line.Append(')').ToString());
    }

    private static long Ms(long ticks) => (long)Stopwatch.GetElapsedTime(0, ticks).TotalMilliseconds;
}
