using System;
using System.Net;
using System.Net.NetworkInformation;
using System.Threading;
using System.Threading.Tasks;
using SteamKit2;
using SteamKit2.Internal;

namespace Liascape.Helpers;

// ONE shared anonymous session on Steam's client protocol (the CM servers the Steam client — and so Wallpaper Engine — talks
// to): no account, no Web API key, no steamcommunity.com. Used by the trailer lookup and the Workshop Browse source
// (SteamWorkshopDetails). Shared rather than one session per call because a session costs more than the request it carries
// (measured: connect 0.83–1.85 s — the first one also fetches the server list —, anonymous logon 0.38–0.8 s,
// one QueryFiles page of 100 0.5–1.3 s): per call a Browse page took 2.3–4 s, on the kept session ~1 s.
//   - Lazily connected on first use; a dropped connection (Steam restarts its CMs, the network goes away) is simply
//     reconnected by the next request.
//   - Requests are serialized (one at a time) — politeness, and the trailer job's batches interleave with Browse pages
//     instead of queueing behind the whole job.
//   - Disconnected after IdleMinutes without a request.
//   - Every call has a deadline: UseAsync returns null (never throws) when the servers can't be reached, refuse the
//     logon, or don't answer in time — the caller then falls back to page reading. After a failed connect it doesn't try
//     again for RetryAfterFailSeconds (each caller would otherwise wait its whole deadline before falling back).
//   - Warm() connects ahead of a Browse request the UI expects (the Browse tab or the Workshop's Sources row hovered), so that
//     request skips the connect + logon; Warm says what keeps it cheap and quiet.
//   - `serve` stopping closes it and opens no other (Shutdown): SteamKit2 runs a TCP session's network loop on a
//     foreground thread, so an open session keeps a SIGTERMed backend alive past its host's stop until the idle
//     disconnect (up to IdleMinutes), far beyond a service manager's stop timeout.
//     Guard: scripts/test-backend-stop.sh "steam", "qr", "lookup".
//   - A session Steam logs off closes at once (SteamKit2 keeps its connection open). Guard: steam-selftest "steam session".
public static class SteamAnonymous
{
    private const int IdleMinutes = 3, RetryAfterFailSeconds = 60, WarmBackoffMinutes = 5;
    private static readonly TimeSpan WarmTimeout = TimeSpan.FromSeconds(10);

    private sealed class Conn
    {
        public readonly SteamClient Client = NewClient();
        public readonly CallbackManager Manager;
        public readonly SteamUser User;
        public readonly PublishedFile Pub;
        public readonly TaskCompletionSource<bool> Ready = new(TaskCreationOptions.RunContinuationsAsynchronously);
        public volatile bool Dead; // no use for a request any more: logged off, disconnected or closed
        private int _closed;       // Close ran: the transport was told to go, whatever Dead said

        public Conn()
        {
            Manager = new CallbackManager(Client);
            User = Client.GetHandler<SteamUser>()!;
            Pub = Client.GetHandler<SteamUnifiedMessages>()!.CreateService<PublishedFile>();
            Manager.Subscribe<SteamClient.ConnectedCallback>(_ => User.LogOnAnonymous());
            Manager.Subscribe<SteamClient.DisconnectedCallback>(_ => { Dead = true; Ready.TrySetResult(false); });
            Manager.Subscribe<SteamUser.LoggedOnCallback>(cb => Ready.TrySetResult(cb.Result == EResult.OK));
            // SteamKit2 keeps the transport open after Steam logs a session off: it goes now, not when the next request
            // opens another session or `serve` stops
            Manager.Subscribe<SteamUser.LoggedOffCallback>(_ => Close());
            // the callback pump: lives as long as the connection
            new Thread(() => { while (!Dead) Manager.RunWaitCallbacks(TimeSpan.FromMilliseconds(250)); })
            { IsBackground = true, Name = "lia-steam-cm" }.Start();
            Connect(Client);
        }

        // Once per session, and even when Dead already holds: a session that is no use any more may still hold its
        // connection (and the foreground thread under it). Disconnect can wait on a connect still asking Steam's directory
        // for a server (Shutdown says why that matters).
        public void Close()
        {
            if (Interlocked.Exchange(ref _closed, 1) == 1) return;
            Dead = true;
            Ready.TrySetResult(false); // a connect still waiting for its logon ends now (the pump may stop before the callback)
            try { User.LogOff(); Client.Disconnect(); } catch { }
        }
    }

    // Every SteamKit2 client's connect (this session, the sign-in's): Steam's CM servers, or in a test the stand-in CM that
    // LIASCAPE_STEAM_CM_SERVER names (a loopback ip:port, reached over TCP like a real CM; nothing else is accepted), so a
    // test can hold a session open without reaching Steam.
    internal static void Connect(SteamClient client)
    {
        if (Loopback("LIASCAPE_STEAM_CM_SERVER") is { } ep)
            client.Connect(SteamKit2.Discovery.ServerRecord.CreateSocketServer(ep));
        else client.Connect();
    }

    // Every SteamKit2 client (this session's, the sign-ins'). A connect with no CM named first asks Steam's directory web
    // API for one; in a test LIASCAPE_STEAM_DIRECTORY (a loopback ip:port, nothing else is accepted) answers for that
    // directory, so a test can hold a connect in that lookup without reaching Steam.
    internal static SteamClient NewClient() =>
        Loopback("LIASCAPE_STEAM_DIRECTORY") is { } ep
            ? new SteamClient(SteamConfiguration.Create(b => b.WithWebAPIBaseAddress(new Uri($"http://{ep}/"))))
            : new SteamClient();

    private static IPEndPoint? Loopback(string variable) =>
        Environment.GetEnvironmentVariable(variable) is { Length: > 0 } v && IPEndPoint.TryParse(v, out var ep) && IPAddress.IsLoopback(ep.Address)
            ? ep : null;

    // steam-selftest: a session of its own, never the shared one, on whatever Connect reaches (the selftest's stand-in CM).
    internal static (SteamClient Client, Action Close) OpenTestSession() { var c = new Conn(); return (c.Client, c.Close); }

    private static readonly SemaphoreSlim _one = new(1, 1);
    private static readonly object _gate = new(); // a new session vs Shutdown
    private static bool _stopped;
    private static readonly CancellationTokenSource _stopping = new();
    internal static CancellationToken Stopping => _stopping.Token; // cancelled by Shutdown
    private static Conn? _conn;
    private static long _lastUse, _failedAt = long.MinValue / 2, _warmFailedAt = long.MinValue / 2; // Environment.TickCount64
    private static int _warming;
    private static readonly Timer _idle = new(_ => CloseIfIdle(), null, TimeSpan.FromSeconds(30), TimeSpan.FromSeconds(30));

    // `serve` is stopping (ServerHost's ApplicationStopping): the session goes now, no request or warm-up opens another, and
    // every other Steam client session ends too — the sign-ins' and the token renewal's tokens link Stopping (SteamOps,
    // SteamAuthService): each holds the same kind of TCP session, and a QR sign-in waits for the phone without end.
    // The session closes off the stopping callback: SteamKit2's Disconnect waits for a connect still asking Steam's directory
    // for a server, a web request nothing cancels, and the host's stop would wait for it. Nothing keeps the process alive
    // meanwhile (that connect has no connection thread yet), and a connected session's thread holds the exit only until
    // Close ends it. Guard: scripts/test-backend-stop.sh "lookup".
    public static void Shutdown()
    {
        Conn? c;
        lock (_gate) { _stopped = true; c = _conn; _conn = null; }
        _idle.Change(Timeout.Infinite, Timeout.Infinite);
        _stopping.Cancel();
        if (c != null) _ = Task.Run(c.Close);
    }

    private static void CloseIfIdle()
    {
        if (_conn is not { Dead: false } c || Environment.TickCount64 - Interlocked.Read(ref _lastUse) < IdleMinutes * 60_000L) return;
        if (!_one.Wait(0)) return;
        try { if (ReferenceEquals(_conn, c)) { c.Close(); _conn = null; Console.WriteLine("steam-cm: idle — disconnected"); } }
        finally { _one.Release(); }
    }

    // Runs `work` on the logged-on session (one request at a time). null = Steam's servers unreachable / refused / no
    // answer within `timeout` (waiting for an earlier request included) — or `work` itself returned null.
    public static async Task<T?> UseAsync<T>(Func<PublishedFile, Task<T?>> work, TimeSpan timeout, CancellationToken ct = default) where T : class
    {
        if (Environment.TickCount64 - Interlocked.Read(ref _failedAt) < RetryAfterFailSeconds * 1000L) return null;
        using var cts = CancellationTokenSource.CreateLinkedTokenSource(ct);
        cts.CancelAfter(timeout);
        try { await _one.WaitAsync(cts.Token).ConfigureAwait(false); }
        catch (OperationCanceledException) { return null; }
        try
        {
            Interlocked.Exchange(ref _lastUse, Environment.TickCount64);
            var c = await ConnectedAsync(cts.Token, ct, warm: false).ConfigureAwait(false);
            if (c == null) return null;
            try { return await work(c.Pub).WaitAsync(cts.Token).ConfigureAwait(false); }
            // the CALLER gave up (a stale Browse prefetch, a page that was left): the connection is fine — its answer is just dropped
            catch (OperationCanceledException) when (ct.IsCancellationRequested) { return null; }
            catch (Exception e)
            {
                // a request that failed or hung: the connection may be half-dead — start a fresh one next time
                Console.WriteLine($"steam-cm: request failed ({(e is OperationCanceledException ? "no answer in time" : e.GetType().Name)}) — reconnecting next time");
                c.Close(); _conn = null;
                return null;
            }
            finally { Interlocked.Exchange(ref _lastUse, Environment.TickCount64); }
        }
        finally { _one.Release(); }
    }

    // The session, connected and logged on (the kept one, else a new one), or null. Called holding _one. A failed warm-up
    // holds back only further warm-ups (WarmBackoffMinutes), never the request path (its no-retry gap): a network that
    // comes up a moment later still serves the next real Browse page over the client protocol.
    // A caller that leaves while it connects leaves the connect running: the session is everyone's, and the next request (the
    // page asked instead) goes on from there instead of paying the connect and logon again.
    // Guard: steam-selftest "steam session: a caller that leaves …"
    private static async Task<Conn?> ConnectedAsync(CancellationToken deadline, CancellationToken callerCt, bool warm)
    {
        var c = _conn;
        if (c is { Dead: false } && c.Ready.Task is { IsCompletedSuccessfully: true, Result: true }) return c;
        if (c is not { Dead: false }) // else a connect an earlier caller left: this one waits for it
        {
            try { TestNetwork.Check($"steam-cm: connect to Steam's client protocol{(warm ? " (warm-up)" : "")}"); }
            catch (System.Net.Http.HttpRequestException) { return null; }
            lock (_gate)
            {
                if (_stopped) return null;
                c = _conn = new Conn();
            }
        }
        var t0 = Environment.TickCount64;
        bool ok;
        try { ok = await c.Ready.Task.WaitAsync(deadline).ConfigureAwait(false); }
        catch (OperationCanceledException) { ok = false; }
        if (!ok && callerCt.IsCancellationRequested) return null; // the caller gave up, not Steam
        if (!ok)
        {
            c.Close(); _conn = null;
            if (warm)
            {
                Interlocked.Exchange(ref _warmFailedAt, Environment.TickCount64);
                Console.WriteLine($"steam-cm: warm-up couldn't reach Steam's servers — no warm-up for {WarmBackoffMinutes} min");
            }
            else
            {
                Interlocked.Exchange(ref _failedAt, Environment.TickCount64);
                Console.WriteLine($"steam-cm: Steam's servers unreachable / refused the anonymous logon — not retried for {RetryAfterFailSeconds} s");
            }
            return null;
        }
        Console.WriteLine($"steam-cm: connected + logged on anonymously in {Environment.TickCount64 - t0} ms{(warm ? " (warm-up)" : "")}");
        return c;
    }

    // Connects in the background when no session is up, so the request the UI expects next skips the connect + logon.
    // Never blocks (the connect runs on the thread pool), never throws and never reaches the user: the word it returns
    // is for the caller's log. Cheap and quiet:
    //   - one connection at most: nothing when a session is up (that only counts as a use, so the idle disconnect waits),
    //     a warm-up already runs, or a request holds the session (it connects anyway);
    //   - no retry storm: nothing inside the request path's no-retry gap, for WarmBackoffMinutes after a failed warm-up,
    //     or while no network interface is up (offline);
    //   - its session is the shared one, dropped after IdleMinutes unused like any other;
    //   - tests never reach Steam: nothing while LIASCAPE_STEAM_CM_FIXTURE answers for Steam (the UI matrix, the Workshop
    //     tests) or LIASCAPE_WORKSHOP_FALLBACK=1 keeps Browse off the client protocol.
    // Guard: steam-selftest "warm-up"; probe-steam browse:warm.
    public static string Warm()
    {
        if (Environment.GetEnvironmentVariable("LIASCAPE_STEAM_CM_FIXTURE") is { Length: > 0 }
            || Environment.GetEnvironmentVariable("LIASCAPE_WORKSHOP_FALLBACK") == "1") return "test";
        if (_conn is { Dead: false }) { Interlocked.Exchange(ref _lastUse, Environment.TickCount64); return "connected"; }
        var now = Environment.TickCount64;
        if (now - Interlocked.Read(ref _failedAt) < RetryAfterFailSeconds * 1000L
            || now - Interlocked.Read(ref _warmFailedAt) < WarmBackoffMinutes * 60_000L) return "backoff";
        if (!NetworkInterface.GetIsNetworkAvailable()) return "offline";
        if (Interlocked.Exchange(ref _warming, 1) == 1) return "warming";
        if (!_one.Wait(0)) { Interlocked.Exchange(ref _warming, 0); return "busy"; }
        _ = Task.Run(async () =>
        {
            try
            {
                Interlocked.Exchange(ref _lastUse, Environment.TickCount64);
                using var cts = new CancellationTokenSource(WarmTimeout);
                await ConnectedAsync(cts.Token, CancellationToken.None, warm: true).ConfigureAwait(false);
                Interlocked.Exchange(ref _lastUse, Environment.TickCount64);
            }
            catch (Exception e) { Console.WriteLine($"steam-cm: warm-up failed ({e.GetType().Name})"); }
            finally { _one.Release(); Interlocked.Exchange(ref _warming, 0); }
        });
        return "started";
    }
}
