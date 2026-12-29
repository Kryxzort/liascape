using System;
using System.IO;
using System.Net.Http;
using System.Text.Json;
using System.Threading;
using System.Threading.Tasks;

namespace Liascape.Helpers;

// EVERY request to steamcommunity.com goes through here (docs/decisions.md § "Gate every steamcommunity.com request
// app-wide"). Steam limits steamcommunity.com per IP, and once tripped it refuses for 30+ minutes — the user's own
// browser included — after a burst of ~150 page reads close together (measured).
// Each feature pacing itself isn't enough: Browse fetches pages in parallel (+ a prefetch), the background trailer lookup
// runs beside it, and a backend restart would forget Steam had just said "slow down" and start asking again at once.
//   - Spacing: request STARTS are spaced app-wide — InteractiveGapMs for what the user clicked (Browse, subscribe),
//     BackgroundGapMs for background work, which also stays BackgroundQuietMs behind the last interactive request (the
//     user's browsing goes first). Only the start slot is serialized, never the whole request — Browse stays snappy.
//   - Cooldown: a 429 (or Steam's 403 "too many", reported by the caller via Trip) stops ALL steamcommunity requests for
//     Steam's `Retry-After` if it sent one, else 10 min doubling per repeat (cap 60), reset by the next success. Saved to
//     $XDG_CACHE_HOME/liascape/steam-cooldown.json, so a restart keeps honouring it.
//   - During a cooldown nothing is sent: SendAsync throws SteamCooldownException at once — a background job waits it out
//     (CooldownRemaining), something the user clicked fails fast with "try again in N min" instead of adding requests.
//   - Changed fires when a cooldown starts or grows and when it ends (a timer at its end, also for one read back from the
//     file): `serve` sends the pages `steam-cooldown` (Web/SteamOps.cs CooldownChanged), whose `cooldownMs` is the one end
//     the UI counts down to.
//     Guard: scripts/test-workshop-social.sh § 4 "the cooldown's state and events"
// Not here: Steam sign-in (once, user-driven), api.steampowered.com (a separate host and limit).
public static class SteamGate
{
    public enum Kind { Interactive, Background }
    // Steam publishes no steamcommunity.com limit; the one measured is the trip at ~150 page reads close together. Background
    // work at 4 s a start takes 10 min to reach 150, so it can't be the burst; an interactive start every 500 ms only gets
    // there with 75 s of non-stop clicking (a Browse fallback load is 2 pages: SteamWorkshopService.FallbackPagesPerLoad).
    // The 429 cooldown below is the backstop for what spacing can't foresee.
    private const int InteractiveGapMs = 500, BackgroundGapMs = 4000, BackgroundQuietMs = 10_000, BaseCooldownMin = 10, MaxCooldownMin = 60;
    private static readonly SemaphoreSlim _slot = new(1, 1);
    private static long _lastStart, _lastInteractive; // Environment.TickCount64
    private static readonly object _lock = new();
    private static DateTimeOffset _until = DateTimeOffset.MinValue;
    private static int _strikes;
    private static bool _loaded;
    private static Timer? _endTimer;

    // a cooldown started, grew or ended; raised on the thread pool, never under the lock
    public static event Action? Changed;

    private static string StateFile => Path.Combine(
        Environment.GetEnvironmentVariable("XDG_CACHE_HOME") is { Length: > 0 } x ? x
            : Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.UserProfile), ".cache"),
        "liascape", "steam-cooldown.json");

    private sealed record State(DateTimeOffset Until, int Strikes);

    private static void Load()
    {
        if (_loaded) return;
        _loaded = true;
        try { if (JsonSerializer.Deserialize<State>(File.ReadAllText(StateFile)) is { } s) { _until = s.Until; _strikes = s.Strikes; } }
        catch { /* none yet / unreadable → no cooldown */ }
        ArmEnd(); // a cooldown from before a restart still ends with an event
    }

    // under _lock: the end's timer follows _until (a cooldown that grew moves it; none left, none armed)
    private static void ArmEnd()
    {
        _endTimer?.Dispose(); _endTimer = null;
        var left = _until - DateTimeOffset.UtcNow;
        if (left <= TimeSpan.Zero) return;
        _endTimer = new Timer(_ => Ended(), null, left + TimeSpan.FromMilliseconds(20), Timeout.InfiniteTimeSpan);
    }

    private static void Ended()
    {
        lock (_lock)
        {
            // a timer that fired a little early (or a cooldown that grew meanwhile) waits for the real end
            if (_until > DateTimeOffset.UtcNow) { ArmEnd(); return; }
            _endTimer?.Dispose(); _endTimer = null;
        }
        Raise();
    }

    private static void Raise()
    {
        if (Changed is not { } h) return;
        ThreadPool.QueueUserWorkItem(_ => { try { h(); } catch (Exception e) { Console.WriteLine($"steam: cooldown event: {e.Message}"); } });
    }

    private static void Save()
    {
        try
        {
            Directory.CreateDirectory(Path.GetDirectoryName(StateFile)!);
            var tmp = StateFile + "." + Environment.ProcessId + ".tmp";
            File.WriteAllText(tmp, JsonSerializer.Serialize(new State(_until, _strikes)));
            File.Move(tmp, StateFile, overwrite: true);
        }
        catch { }
    }

    public static TimeSpan CooldownRemaining
    {
        get { lock (_lock) { Load(); var r = _until - DateTimeOffset.UtcNow; return r > TimeSpan.Zero ? r : TimeSpan.Zero; } }
    }

    // Steam said "too many": stop every steamcommunity request for its Retry-After, else 10 min doubling (cap 60).
    public static void Trip(TimeSpan? retryAfter = null)
    {
        bool grew = false;
        lock (_lock)
        {
            Load();
            _strikes++;
            var minutes = Math.Min(MaxCooldownMin, BaseCooldownMin * (1 << Math.Min(_strikes - 1, 6)));
            var wait = retryAfter is { } ra && ra > TimeSpan.Zero ? ra : TimeSpan.FromMinutes(minutes);
            var until = DateTimeOffset.UtcNow + wait;
            if (until > _until) { _until = until; grew = true; ArmEnd(); }
            Save();
            Console.WriteLine($"steam: rate-limited — pausing every Steam Community request for {Math.Ceiling(wait.TotalMinutes)} min (strike {_strikes})");
        }
        if (grew) Raise();
    }

    // steam-selftest only (a private HOME): end a cooldown it tripped, so its later checks reach the fake answers again
    internal static void ResetForSelfTest()
    {
        lock (_lock) { Load(); _until = DateTimeOffset.MinValue; _strikes = 0; Save(); ArmEnd(); }
        Raise();
    }

    private static void Succeeded()
    {
        lock (_lock) { if (_strikes == 0) return; _strikes = 0; Save(); }
    }

    public static async Task<HttpResponseMessage> SendAsync(HttpRequestMessage req, Kind kind, CancellationToken ct = default)
    {
        if (CooldownRemaining is { } cd && cd > TimeSpan.Zero) throw new SteamCooldownException(cd);
        await _slot.WaitAsync(ct).ConfigureAwait(false);
        try
        {
            long now = Environment.TickCount64;
            long wait = Math.Max(0, (kind == Kind.Background ? BackgroundGapMs : InteractiveGapMs) - (now - _lastStart));
            if (kind == Kind.Background) wait = Math.Max(wait, BackgroundQuietMs - (now - _lastInteractive));
            if (wait > 0) await Task.Delay((int)wait, ct).ConfigureAwait(false);
            if (CooldownRemaining is { } cd2 && cd2 > TimeSpan.Zero) throw new SteamCooldownException(cd2);
            _lastStart = Environment.TickCount64;
            if (kind == Kind.Interactive) _lastInteractive = _lastStart;
        }
        finally { _slot.Release(); }
        // Once a page read is on its way Steam has counted it, and its answer may be the 429 every later request must know of:
        // a caller that leaves (a Browse page left) stops waiting, but the answer is still read for that. A write keeps the
        // caller's own cancellation. Guard: scripts/test-browse-stream.sh "left: Steam's 429 …"
        if (req.Method != HttpMethod.Get) return await AnsweredAsync(req, ct).ConfigureAwait(false);
        var answer = AnsweredAsync(req, CancellationToken.None);
        try { return await answer.WaitAsync(ct).ConfigureAwait(false); }
        catch (OperationCanceledException) when (ct.IsCancellationRequested)
        {
            _ = answer.ContinueWith((t) => { if (t.IsCompletedSuccessfully) t.Result.Dispose(); else _ = t.Exception; }, TaskScheduler.Default);
            throw;
        }
    }

    // sent, and what its answer says of Steam's limit written down
    private static async Task<HttpResponseMessage> AnsweredAsync(HttpRequestMessage req, CancellationToken ct)
    {
        var resp = await HttpClientProvider.Client.SendAsync(req, ct).ConfigureAwait(false);
        if ((int)resp.StatusCode == 429)
        {
            var ra = resp.Headers.RetryAfter is { } h ? h.Delta ?? (h.Date is { } d ? d - DateTimeOffset.UtcNow : null) : null;
            Trip(ra);
        }
        else if (resp.IsSuccessStatusCode) Succeeded();
        return resp;
    }
}

public sealed class SteamCooldownException(TimeSpan remaining)
    : Exception($"Steam is limiting requests from this connection — try again in {Math.Max(1, (int)Math.Ceiling(remaining.TotalMinutes))} min")
{
    public TimeSpan Remaining { get; } = remaining;
    // API: every 429 an endpoint answers for the cooldown (app/ui/src/api/client.ts apiError): the words and how long is left,
    // so a page that hears of it from a refusal before the steam-status event counts down to the backend's end, not a guess
    public Liascape.Web.ErrorAnswer Body => new(Message, CooldownMs: (long)Math.Ceiling(Math.Max(0, Remaining.TotalMilliseconds)));
}
