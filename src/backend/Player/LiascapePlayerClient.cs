using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.IO;
using System.Linq;
using System.Net.Sockets;
using System.Runtime.InteropServices;
using System.Text;
using System.Text.Json;
using System.Threading;
using System.Threading.Tasks;
using Liascape.Helpers;

namespace Liascape.Player;

// An liascape-player API error object ({code, message, hint}) — every one carries a hint saying what to do next.
public sealed class LiascapePlayerException(string code, string message, string hint) : Exception(message)
{
    public string Code { get; } = code;
    public string Hint { get; } = hint;
    public override string ToString() => $"{Code}: {Message} (hint: {Hint})";
}

// The player's low-VRAM hold (`hello.vram_hold`, `vram.held` / `vram.waiting`): free video memory now and what it waits
// for (MiB; null before its first sample); StandIn "still" once `switch` mode found nothing lighter to play. Or, with
// StandIn "switched", `switch` mode's lighter item playing in From's place (`hello.vram_switch`, `vram.switched`).
public sealed record VramHoldInfo(double? FreeMib, double? NeededMib, string? StandIn = null, string? From = null);

// The liascape-player Command API client: JSON Lines over the unix socket (docs/player/modules/command-api.md). One persistent request connection (serialized; reconnects after any error/timeout)
// + one subscribed event connection read on a background thread (reconnects with backoff when the
// player restarts).
public sealed class LiascapePlayerClient
{
    private static LiascapePlayerClient? _shared;
    private static readonly object _sharedLock = new();

    // The process-wide client on the default socket. The self-test swaps in a private one.
    public static LiascapePlayerClient Shared
    {
        get { lock (_sharedLock) return _shared ??= new LiascapePlayerClient(DefaultSocketPath()); }
        set { lock (_sharedLock) _shared = value; }
    }
    public static void ResetShared() { lock (_sharedLock) { _shared?.StopEvents(); _shared = null; } }

    [DllImport("libc")] private static extern uint getuid();

    // Mirrors src/player/src/paths.rs: $LIASCAPE_PLAYER_SOCKET, else $XDG_RUNTIME_DIR/liascape/liascape-player.sock
    // (else /run/user/<uid>/liascape/liascape-player.sock).
    public static string DefaultSocketPath()
    {
        var env = Environment.GetEnvironmentVariable("LIASCAPE_PLAYER_SOCKET");
        if (!string.IsNullOrEmpty(env)) return env;
        var rt = Environment.GetEnvironmentVariable("XDG_RUNTIME_DIR");
        if (string.IsNullOrEmpty(rt)) { try { rt = $"/run/user/{getuid()}"; } catch { rt = Path.GetTempPath(); } }
        return Path.Combine(rt, "liascape", "liascape-player.sock");
    }

    public LiascapePlayerClient(string socketPath) { SocketPath = socketPath; }

    public string SocketPath { get; }
    // EnsureRunning may `setsid liascape-player serve` when nothing answers. Off for the self-test.
    public bool AutoSpawn { get; set; } = true;
    // The COMPOSITOR's pid from `hello` (refreshed on every new connection) — auto-mute ownership.
    // Under a supervisor this is the supervisor's CHILD, not the process EnsureRunning/the self-test
    // spawned — never signal this pid alone while SupervisorPid is set (the supervisor treats that as
    // a crash and restarts it).
    public int? PlayerPid { get; private set; }
    // The supervisor's own pid from `hello.supervisor_pid` — null when unsupervised (`--no-supervise`)
    // or before the first `hello`. Kill/stop fallbacks target THIS pid when it's set (.claude/rules/
    // docs/player/modules/persistence.md § Supervisor; .claude/rules/backend/player-adapter.md).
    public int? SupervisorPid { get; private set; }
    // Bumped whenever a connection reaches a different COMPOSITOR process (a restart, supervised or
    // not — corr ids restart at tr-1 either way) → waiters re-check.
    public int Generation { get; private set; }
    // Last start/request failure, for /player-engine (null = fine).
    public string? LastError { get; private set; }
    // `hello.capabilities` of the player this client last greeted (empty before the first hello) —
    // `scene` when its liascape-scene-worker AND WE's assets dir resolve (docs/player/modules/scene-source.md).
    public IReadOnlySet<string> Capabilities { get; private set; } = new HashSet<string>();
    // the capabilities are from the CURRENT request connection's `hello` (a dropped connection — the player
    // quit, crashed, was restarted with another environment — may lead to another process: greet it first)
    private volatile bool _capsKnown, _capsEver;

    // Can liascape-player play a scene here? The running player's own word (its `scene`
    // capability) when one answers; else `liascape-player scene-check` (the same rule, run with this backend's
    // environment), cached 30 s. Hot path (every next/prev/random's skip check, sometimes under
    // PlayerHelper's lock): at most one quick `hello` per connection; a stalled player → its last word.
    public bool ScenesAvailable => FromPlayer() ?? NoPlayerCheck().Available;

    private bool? FromPlayer()
    {
        if (!SocketExists) return null;
        // twice: the first request after the player went away fails on the dead connection (EPIPE), the
        // second greets whatever answers on the socket now
        for (int i = 0; i < 2 && !_capsKnown && !IsStalled; i++) { try { Call("hello", null, QuickMs); } catch (LiascapePlayerException) { } }
        return _capsKnown || (IsStalled && _capsEver) ? Capabilities.Contains("scene") : null;
    }

    // The running player's word on a capability (the `FromPlayer` rule; no player answering → no).
    // `fresh` greets it again: `automute` comes and goes with the audio bus, so a connection's first `hello` — a
    // player just started, its bus not up yet — isn't its last word on it.
    public bool HasCapability(string cap, bool fresh = false)
    {
        if (!SocketExists) return false;
        if (fresh && !IsStalled) { try { Call("hello", null, QuickMs); } catch (LiascapePlayerException) { } }
        for (int i = 0; i < 2 && !_capsKnown && !IsStalled; i++) { try { Call("hello", null, QuickMs); } catch (LiascapePlayerException) { } }
        return (_capsKnown || (IsStalled && _capsEver)) && Capabilities.Contains(cap);
    }

    // (available, why not, WE's assets dir) — `/player-engine.scenes`. `withAssets` reads the running
    // player's resolved assets dir too (one more quick `get`; the status endpoint only).
    public (bool Available, string? Reason, string? AssetsDir) SceneStatus(bool withAssets)
    {
        if (FromPlayer() is not bool can) { var n = NoPlayerCheck(); return (n.Available, n.Reason, n.AssetsDir); }
        string? assets = null;
        if (withAssets)
            try { assets = Call("get", new Dictionary<string, object?> { ["path"] = "player.scene_assets_resolved" }, QuickMs).GetProperty("value").GetString() is { Length: > 0 } a ? a : null; }
            catch (LiascapePlayerException) { }
        if (can) return (true, null, assets);
        // the same rule in this backend's environment — usually the same reason. Its renderer word is not the player's:
        // never the latch while a player answers (its hello and facts are)
        var chk = SceneCheck();
        return (false, "the running liascape-player can't play scenes" + (chk.Reason != null ? $": {chk.Reason}"
            : " (its liascape-scene-worker or WE's assets dir didn't resolve in its environment — `liascape-player ctl get '{\"path\":\"player.scene_assets_resolved\"}'`)"),
            assets ?? chk.AssetsDir);
    }

    // Why no scene can play here, latched: a scene worker couldn't load the scene renderer (LWE's core gone), null once
    // one loads it again. Set from every hello's `scene_renderer_missing` (the running player's word, ApplyPlayerWord);
    // while no player answers, from scene-check's `renderer_missing` (NoPlayerCheck: what a player started now would
    // run, in the backend's environment), else it keeps its last value. The UI greys every scene with it under
    // liascape-player. Guards: adapter IT § "a scene worker that can't load the scene renderer", self-test
    // RendererLatchAssertions.
    public string? RendererMissing { get; private set; }
    // raised (on the thread that read the change) when RendererMissing changes: the handler must not block
    public event Action<string?>? RendererMissingChanged;
    private readonly object _rendererLock = new();
    // hellos that carried the player's renderer word: a scene-check started before one never overwrites it
    private long _playerWords;
    internal long PlayerWordMark() { lock (_rendererLock) return _playerWords; }
    internal void ApplyPlayerWord(string? reason)
    {
        bool changed;
        lock (_rendererLock) { _playerWords++; changed = reason != RendererMissing; RendererMissing = reason; }
        if (changed) RaiseRendererMissing(reason);
    }
    // scene-check's word, taken only if no player said anything since `mark` (scene-check runs up to 5 s: a player that
    // came up meanwhile greeted with its own word, and nothing would correct a stale "missing" over it)
    internal bool ApplyNoPlayerWord(string? reason, long mark)
    {
        bool changed;
        lock (_rendererLock)
        {
            if (_capsKnown || _playerWords != mark) return false;
            changed = reason != RendererMissing; RendererMissing = reason;
        }
        if (changed) RaiseRendererMissing(reason);
        return true;
    }
    private void RaiseRendererMissing(string? reason)
    {
        try { RendererMissingChanged?.Invoke(reason); } catch (Exception ex) { Log($"renderer handler threw: {ex.Message}"); }
    }
    // the scene word (ScenesAvailable: a hello, else scene-check) refreshed off the caller's thread, one at a time: a
    // reader that must not wait (`/current`) gets the latch as it stands, a change follows as RendererMissingChanged
    private int _wordKick;
    public void KickSceneWord()
    {
        if (Interlocked.Exchange(ref _wordKick, 1) == 1) return;
        _ = Task.Run(() => { try { _ = ScenesAvailable; } catch (Exception ex) { Log($"scene word: {ex.Message}"); } finally { Volatile.Write(ref _wordKick, 0); } });
    }
    // The player's low-VRAM hold: how much video memory is free and how much it waits for before the wallpapers play
    // again, null when nothing is held. Set from a hello's `vram_hold` / `vram_switch` (ApplyHelloVram) and live from
    // the `vram.*` events (ApplyVramEvent); VramHoldChanged → the UI's notice (PlayerHelper.OnVramHold). Guard: adapter
    // IT § "the low-VRAM hold is visible".
    public VramHoldInfo? VramHold { get; private set; }
    // raised (on the thread that read the change) when VramHold changes: the handler must not block
    public event Action<VramHoldInfo?>? VramHoldChanged;
    private readonly object _vramLock = new();
    // live low-VRAM events applied so far: a hello's snapshot is older than any that landed after the hello was asked
    private long _vramEvents;
    internal long VramEventsSeen { get { lock (_vramLock) return _vramEvents; } }
    // fresh hellos asked in a row for snapshots turned down (ApplyHelloVram); reset by one applied
    private int _vramRechecks;
    private const int VramRecheckMax = 3;
    // `live`: an event, always applied (and counted); else a hello asked when VramEventsSeen was `askedAt`. false = a
    // hello's snapshot turned down that differs from what the events left
    private bool SetVramHold(Func<VramHoldInfo?, VramHoldInfo?> next, bool live, long askedAt = 0)
    {
        VramHoldInfo? hold;
        bool changed;
        lock (_vramLock)
        {
            if (live) _vramEvents++;
            else if (_vramEvents != askedAt) return Equals(next(VramHold), VramHold);
            hold = next(VramHold);
            changed = !Equals(hold, VramHold);
            VramHold = hold;
        }
        if (changed)
            try { VramHoldChanged?.Invoke(hold); } catch (Exception ex) { Log($"vram hold handler threw: {ex.Message}"); }
        return true;
    }
    // A hello's `vram_hold` / `vram_switch` (a backend that connects mid-hold, or a restarted player, learns it here),
    // applied only when no low-VRAM event landed since the hello was asked: the request and the event connections race,
    // so a hello answered just before `vram.switch_ended` can be read after it, and its snapshot would put the ended
    // notice back on the now-playing line. A snapshot turned down that differs from what the events left asks again,
    // off this thread (≤ VramRecheckMax in a row): an event that changes nothing (a `vram.switch_ended` over a hold left
    // from a reconnect gap's missed `vram.released`) must not keep a stale notice up. Guard: player-selftest
    // VramHelloRaceAssertions.
    private void ApplyHelloVram(JsonElement result, long askedAt)
    {
        VramHoldInfo? snap = (result.TryGetProperty("vram_hold", out var vh) ? VramHoldOf(vh) : null)
            ?? (result.TryGetProperty("vram_switch", out var vs) ? VramSwitchOf(vs) : null);
        if (SetVramHold(_ => snap, live: false, askedAt))
        {
            Volatile.Write(ref _vramRechecks, 0);
            return;
        }
        if (Interlocked.Increment(ref _vramRechecks) > VramRecheckMax) return;
        _ = Task.Run(() => { try { Call("hello", null, 1000); } catch (LiascapePlayerException) { } });
    }
    // A live low-VRAM event (`vram.held` / `vram.waiting` / `vram.released` / `vram.switched` / `vram.switch_ended`, from
    // the event thread) → VramHold. A hold let go for the lighter item (`vram.released {reason: switched}`) keeps that
    // item's notice; a `vram.switched` that names none is the hold's still (`stand_in`, its numbers). Every one counts as
    // landed, applied or not (a hello asked before it is older either way).
    internal void ApplyVramEvent(string kind, JsonElement e) =>
        SetVramHold(cur => kind switch
        {
            "vram.held" or "vram.waiting" => VramHoldOf(e),
            "vram.released" when Prop(e, "reason") != "switched" => null,
            "vram.switched" => VramSwitchOf(e) ?? VramHoldOf(e),
            "vram.switch_ended" when cur?.StandIn == "switched" => null,
            _ => cur,
        }, live: true);
    // a `vram_hold` object (hello) or a `vram.held` event's fields → the hold; null when it isn't one
    public static VramHoldInfo? VramHoldOf(JsonElement e)
    {
        if (e.ValueKind != JsonValueKind.Object) return null;
        double? Num(string k) => e.TryGetProperty(k, out var v) && v.ValueKind == JsonValueKind.Number ? v.GetDouble() : null;
        string? Str(string k) => e.TryGetProperty(k, out var v) && v.ValueKind == JsonValueKind.String ? v.GetString() : null;
        return new VramHoldInfo(Num("free_mib"), Num("needed_mib"), Str("stand_in"));
    }
    // a `vram_switch` object (hello) or a `vram.switched` event naming what plays instead (`to`) → the lighter item's
    // notice; null when it names none (nothing fitted: the hold's still, said by a `vram.held` of its own)
    public static VramHoldInfo? VramSwitchOf(JsonElement e)
    {
        if (e.ValueKind != JsonValueKind.Object || !e.TryGetProperty("to", out var to) || to.ValueKind != JsonValueKind.String) return null;
        return new VramHoldInfo(null, null, "switched", e.TryGetProperty("from", out var f) && f.ValueKind == JsonValueKind.String ? f.GetString() : null);
    }

    // greets the player again (its capabilities and renderer word): a `scene.renderer_*` fact says they changed
    public void RefreshHello()
    {
        if (!SocketExists || IsStalled) return;
        try { Call("hello", null, QuickMs); } catch (LiascapePlayerException) { }
    }

    private (long At, bool Available, string? Reason, string? AssetsDir, string? Renderer)? _sceneCheck;

    // No player answers: scene-check is the word, its renderer reason included (what a player started now would run).
    private (bool Available, string? Reason, string? AssetsDir) NoPlayerCheck()
    {
        long mark = PlayerWordMark();
        var r = SceneCheck();
        ApplyNoPlayerWord(r.Renderer, mark);
        return (r.Available, r.Reason, r.AssetsDir);
    }
    private readonly object _sceneCheckLock = new();

    // `liascape-player scene-check` → `{worker, features, assets_dir, ok, reason, renderer_missing}`, exit 0/1; cached 30 s.
    private (bool Available, string? Reason, string? AssetsDir, string? Renderer) SceneCheck()
    {
        lock (_sceneCheckLock)
        {
            if (_sceneCheck is { } c && Environment.TickCount64 - c.At < 30_000) return (c.Available, c.Reason, c.AssetsDir, c.Renderer);
            (bool, string?, string?) r;
            string? renderer = null;
            var bin = PlayerStatus.ResolveBinary();
            if (bin == null) r = (false, PlayerStatus.UnavailableReason, null);
            else
            {
                try
                {
                    var psi = new ProcessStartInfo(bin) { UseShellExecute = false, RedirectStandardOutput = true, RedirectStandardError = true };
                    psi.ArgumentList.Add("scene-check");
                    using var p = Process.Start(psi)!;
                    var outTask = p.StandardOutput.ReadToEndAsync();
                    _ = p.StandardError.ReadToEndAsync();
                    if (!p.WaitForExit(5000)) { try { p.Kill(true); } catch { } r = (false, "`liascape-player scene-check` did not answer within 5 s", null); }
                    else
                    {
                        using var doc = JsonDocument.Parse(outTask.Result);
                        var root = doc.RootElement;
                        bool ok = root.TryGetProperty("ok", out var okEl) && okEl.ValueKind == JsonValueKind.True;
                        r = (ok, ok ? null : Prop(root, "reason") ?? $"`liascape-player scene-check` exited {p.ExitCode}", Prop(root, "assets_dir"));
                        renderer = root.TryGetProperty("renderer_missing", out var rm) && rm.ValueKind == JsonValueKind.Object ? Prop(rm, "reason") : null;
                    }
                }
                catch (Exception e) { r = (false, $"`liascape-player scene-check` failed: {e.Message}", null); }
            }
            _sceneCheck = (Environment.TickCount64, r.Item1, r.Item2, r.Item3, renderer);
            return (r.Item1, r.Item2, r.Item3, renderer);
        }
    }

    // `/health/features` (FeatureHealth): the running player's `hello.health` ({effects, vram, hwdec_interop, scenes},
    // each {ok, reason, …}) — one quick `hello`, never spawns —; no player answering → `liascape-player health` (effects +
    // vram in this backend's environment, what a player it starts would see), cached 30 s. null = no binary / no answer.
    public (JsonElement? Health, bool FromRunning) Health()
    {
        if (SocketExists && !IsStalled)
            try
            {
                var h = Call("hello", null, QuickMs);
                if (h.ValueKind == JsonValueKind.Object && h.TryGetProperty("health", out var he) && he.ValueKind == JsonValueKind.Object)
                    return (he.Clone(), true);
            }
            catch (LiascapePlayerException) { }
        return (HealthCheck(), false);
    }

    private (long At, JsonElement? V)? _healthCheck;
    private JsonElement? HealthCheck()
    {
        lock (_sceneCheckLock)
        {
            if (_healthCheck is { } c && Environment.TickCount64 - c.At < 30_000) return c.V;
            JsonElement? r = null;
            if (PlayerStatus.ResolveBinary() is string bin)
                try
                {
                    var psi = new ProcessStartInfo(bin) { UseShellExecute = false, RedirectStandardOutput = true, RedirectStandardError = true };
                    psi.ArgumentList.Add("health");
                    using var p = Process.Start(psi)!;
                    var outTask = p.StandardOutput.ReadToEndAsync();
                    _ = p.StandardError.ReadToEndAsync();
                    if (!p.WaitForExit(8000)) { try { p.Kill(true); } catch { } }
                    else if (p.ExitCode == 0)
                    {
                        using var doc = JsonDocument.Parse(outTask.Result);
                        r = doc.RootElement.Clone();
                    }
                }
                catch (Exception e) { Log($"`liascape-player health` failed: {e.Message}"); }
            _healthCheck = (Environment.TickCount64, r);
            return r;
        }
    }

    // ---- logging (rate-limited: an identical line at most once per 10 s) ------------------------
    private static readonly Dictionary<string, long> _logSeen = new();
    private static readonly string _logPath = Path.Combine(
        Environment.GetFolderPath(Environment.SpecialFolder.UserProfile), ".cache", "liascape", "liascape-player-adapter.log");
    public static void Log(string msg)
    {
        long now = Environment.TickCount64;
        lock (_logSeen)
        {
            if (_logSeen.TryGetValue(msg, out var t) && now - t < 10_000) return;
            _logSeen[msg] = now;
            if (_logSeen.Count > 512) _logSeen.Clear();
        }
        var line = $"[liascape-player {DateTime.Now:HH:mm:ss.fff}] {msg}";
        try { Console.Error.WriteLine(line); } catch { }
        try { Directory.CreateDirectory(Path.GetDirectoryName(_logPath)!); File.AppendAllText(_logPath, line + "\n"); } catch { }
    }

    // ---- request connection --------------------------------------------------------------------
    private readonly object _cmdLock = new();
    private Socket? _sock;
    private StreamReader? _rd;
    private long _nextId;
    private bool _helloPending;
    // requests sent on the request connection so far (every round trip, internal `hello`s included) —
    // the self-test's requests-per-command evidence
    public long RequestCount => Interlocked.Read(ref _nextId);

    private bool EnsureConnected()
    {
        if (_sock is { Connected: true } && _rd != null) return true;
        Disconnect();
        if (!File.Exists(SocketPath)) return false;
        try
        {
            var s = new Socket(AddressFamily.Unix, SocketType.Stream, ProtocolType.Unspecified);
            s.Connect(new UnixDomainSocketEndPoint(SocketPath));
            _sock = s;
            _rd = new StreamReader(new NetworkStream(s, ownsSocket: false), new UTF8Encoding(false));
            _helloPending = true;
            _connBorn = SocketBorn();
            return true;
        }
        catch { Disconnect(); return false; }
    }

    private void Disconnect()
    {
        try { _rd?.Dispose(); } catch { }
        try { _sock?.Dispose(); } catch { }
        _rd = null; _sock = null;
        _capsKnown = false; // the next connection may reach another player process
    }

    // Synchronous queries (PlayerHelper may ask while holding its _lock) never wait longer than this.
    public const int QuickMs = 300;

    // Stall breaker: after a request times out, every request fails fast with `timeout` for StallMs —
    // a stopped/stalled player costs ONE timeout, not one per caller (a SIGSTOPped player must not make
    // /settings take seconds). The first request after the window tries for real.
    private const int StallMs = 3000;
    private long _stalledUntil;
    public bool IsStalled => Environment.TickCount64 < Interlocked.Read(ref _stalledUntil);

    // Startup grace (a cold boot): the player binds its socket FIRST, then starts — the PipeWire bus (≤ 500 ms),
    // EGL, CUDA, the catalogue — and answers ~1 s later. A request reaching it in that window is waiting for a STARTING
    // player, not a stalled one: without the grace a 300 ms `get` from another process (the app opening during a restore) trips
    // the breaker on the player the restore just spawned and fails every request for 3 s. So until a player answered this client
    // once, a request waits for its first answer up to StartGraceMs after its socket was bound (the socket file's mtime
    // = its bind time; a supervised restart's child binds anew), and the request connection's lock as long. Only once
    // that runs out does a timeout trip the breaker. A player that answered once gets QuickMs as before.
    // And while THIS process is starting one (EnsureRunning / UpgradeInPlace, `_spawningUntil`), a request waits for the
    // socket to appear (≤ StartGraceMs) instead of failing with "no player".
    public const int StartGraceMs = 5000;
    private long _spawningUntil;
    // bind times as UTC ticks (0 = none) — read without the request lock, so plain longs (atomic), not DateTime?
    private long _connBorn;     // the socket the request connection reached
    private long _answeredBorn; // the socket whose player last answered

    private long SocketBorn()
    {
        try { return File.Exists(SocketPath) ? File.GetLastWriteTimeUtc(SocketPath).Ticks : 0; } catch { return 0; }
    }

    // How long a request may still wait for a player that is starting (0 = none is): its socket's grace when no
    // player on it answered us yet, or the rest of this process's own start.
    private int StartingMs()
    {
        long ms = 0;
        long born = _sock != null ? _connBorn : SocketBorn();
        if (born != 0 && born != _answeredBorn)
        {
            double age = Math.Max(0, (DateTime.UtcNow.Ticks - born) / (double)TimeSpan.TicksPerMillisecond);
            ms = Math.Max(0, StartGraceMs - (long)age);
        }
        long spawning = Interlocked.Read(ref _spawningUntil) - Environment.TickCount64;
        if (spawning > 0) ms = Math.Max(ms, Math.Min(spawning, StartGraceMs));
        return (int)ms;
    }

    // EnsureRunning / UpgradeInPlace: this process is starting a player for up to `ms`.
    internal void BeginStarting(int ms) => Interlocked.Exchange(ref _spawningUntil, Environment.TickCount64 + ms);
    internal void EndStarting() => Interlocked.Exchange(ref _spawningUntil, 0);
    private bool Spawning => Environment.TickCount64 < Interlocked.Read(ref _spawningUntil);

    // Any successful reply (ok or error — both are an answer) clears the breaker. If it HAD been
    // open, this is the "the player answered again" moment — fire Recovered so the adapter can re-push
    // whatever a mutation dropped while the breaker was shut (a set made while stalled is otherwise never
    // replayed).
    private void MarkAnswered()
    {
        _answeredBorn = _connBorn; // this socket's player has started: no startup grace on it any more
        if (Interlocked.Exchange(ref _stalledUntil, 0) != 0)
            try { Recovered?.Invoke(); } catch (Exception ex) { Log($"recovered handler threw: {ex.Message}"); }
    }
    public event Action? Recovered;

    // One request → its reply's `result`. Throws LiascapePlayerException: the player's error object, or
    // `io` (no player / connection lost) / `timeout` (no reply within timeoutMs, the request connection
    // busy for longer than that, or the stall breaker open), each with a hint.
    public JsonElement Call(string cmd, object? args, int timeoutMs = 2000)
    {
        // waiting for the connection counts against the same timeout (a query must not sit behind a
        // switch that waits out its own 2 s on a stalled player) — or a starting player's grace: behind
        // another caller's wait for its first answer (StartingMs)
        int lockMs = Math.Max(timeoutMs, StartingMs());
        if (!Monitor.TryEnter(_cmdLock, Math.Max(1, lockMs)))
            throw new LiascapePlayerException("timeout", $"`{cmd}`: the request connection stayed busy for {lockMs} ms",
                "another request is waiting on a slow player — `liascape-player ctl probe '{\"name\":\"loop\"}'`");
        try
        {
            if (IsStalled)
                throw new LiascapePlayerException("timeout", $"`{cmd}`: liascape-player is not responding (a request timed out < {StallMs / 1000} s ago)",
                    "is it stopped or stalled? `liascape-player ctl probe '{\"name\":\"loop\"}'` — requests resume on their own once it answers");
            if (!EnsureConnected())
            {
                // this process is starting a player: wait for its socket (≤ StartGraceMs) rather than fail
                var sw = Stopwatch.StartNew();
                while (Spawning && sw.ElapsedMilliseconds < StartGraceMs && !EnsureConnected()) Thread.Sleep(25);
                if (_sock == null)
                    throw new LiascapePlayerException("io", $"no liascape-player answering on {SocketPath}",
                        "apply a wallpaper (liascape starts it) or run `liascape-player serve`");
            }
            // a player that hasn't answered us yet may still be starting: wait for its first answer
            timeoutMs = Math.Max(timeoutMs, StartingMs());
            if (_helloPending && cmd != "hello")
            {
                _helloPending = false;
                Greet(cmd, timeoutMs);
                if (!EnsureConnected()) throw new LiascapePlayerException("io", "liascape-player closed the connection", "check `liascape-player ctl logs '{\"min_level\":\"warn\"}'`");
            }
            long id = Interlocked.Increment(ref _nextId);
            var req = new Dictionary<string, object?> { ["id"] = id, ["cmd"] = cmd };
            if (args != null) req["args"] = args;
            var bytes = Encoding.UTF8.GetBytes(JsonSerializer.Serialize(req) + "\n");
            long sentAt = Environment.TickCount64;
            long vramAskedAt = cmd == "hello" ? VramEventsSeen : 0; // before it leaves (ApplyHelloVram)
            int gen2At = GC.CollectionCount(2);
            try
            {
                _sock!.SendTimeout = Math.Max(1, timeoutMs);
                try { _sock.Send(bytes); }
                catch (SocketException) when (!_helloPending)
                {
                    // the player closed this (reused) connection since the last call — the request never
                    // left, so resending it on a fresh connection is safe (a restart: hello first)
                    Disconnect();
                    if (!EnsureConnected()) throw;
                    _helloPending = false;
                    Greet(cmd, timeoutMs);
                    if (!EnsureConnected()) throw;
                    _sock!.SendTimeout = Math.Max(1, timeoutMs);
                    _sock.Send(bytes);
                }
                long deadline = Environment.TickCount64 + timeoutMs;
                while (true)
                {
                    int left = (int)(deadline - Environment.TickCount64);
                    if (left <= 0) throw new TimeoutException();
                    _sock.ReceiveTimeout = left;
                    var line = _rd!.ReadLine() ?? throw new IOException("liascape-player closed the connection");
                    using var doc = JsonDocument.Parse(line);
                    var root = doc.RootElement;
                    // a stale reply (an earlier timed-out request) or an event → not ours
                    if (!root.TryGetProperty("id", out var rid) || rid.ValueKind != JsonValueKind.Number || rid.GetInt64() != id) continue;
                    if (root.TryGetProperty("ok", out var ok) && ok.ValueKind == JsonValueKind.True)
                    {
                        var result = root.TryGetProperty("result", out var r) ? r.Clone() : default;
                        if (cmd == "hello" && result.ValueKind == JsonValueKind.Object && result.TryGetProperty("pid", out var pid))
                        {
                            int p = pid.GetInt32();
                            int? sup = result.TryGetProperty("supervisor_pid", out var supEl) && supEl.ValueKind == JsonValueKind.Number
                                ? supEl.GetInt32() : (int?)null;
                            if (result.TryGetProperty("capabilities", out var capEl) && capEl.ValueKind == JsonValueKind.Array)
                            {
                                Capabilities = capEl.EnumerateArray().Where(x => x.ValueKind == JsonValueKind.String).Select(x => x.GetString()!).ToHashSet();
                                _capsKnown = _capsEver = true;
                                // the running player's word on the scene renderer (a worker couldn't load it), with its capabilities
                                ApplyPlayerWord(result.TryGetProperty("scene_renderer_missing", out var rm) && rm.ValueKind == JsonValueKind.Object
                                    ? Prop(rm, "reason") : null);
                            }
                            // its low-VRAM hold as it stood when it answered, unless an event since says newer
                            ApplyHelloVram(result, vramAskedAt);
                            if (PlayerPid != p)
                            {
                                bool restarted = PlayerPid != null;
                                // the supervisor stayed the same and only its child changed = a supervised
                                // restart (the crash was restarted with `--restore`), not a fresh process
                                // from EnsureRunning (which replaces the supervisor too).
                                bool supervised = restarted && sup != null && sup == SupervisorPid;
                                int? prevPid = PlayerPid;
                                PlayerPid = p; Generation++;
                                _playerIdentity = ProcIdentity.Of(p); // captured once, re-checked before any signal (pid reuse)
                                // corr ids are per player process (tr-1… again) → outcomes recorded for the
                                // old one must not answer waits on the new one
                                if (restarted)
                                {
                                    if (supervised)
                                    {
                                        string info = result.TryGetProperty("restart", out var ri) && ri.ValueKind == JsonValueKind.Object
                                            ? ri.GetRawText() : "null";
                                        Log($"liascape-player supervised restart: compositor {prevPid} -> {p} (supervisor {sup}) restart={info}");
                                    }
                                    try { Restarted?.Invoke(); } catch (Exception ex) { Log($"restart handler threw: {ex.Message}"); }
                                }
                                try { NewProcess?.Invoke(); } catch (Exception ex) { Log($"new-process handler threw: {ex.Message}"); }
                            }
                            if (sup != SupervisorPid) _supervisorIdentity = sup is int sp2 ? ProcIdentity.Of(sp2) : null;
                            if ((sup ?? p) != _serveArgsOf) // a new player process: what a respawn starts (EnsureRunning, UpgradeInPlace)
                            {
                                _serveArgsOf = sup ?? p;
                                _serveArgs = ServeArgs(sup ?? p) ?? _serveArgs;
                            }
                            SupervisorPid = sup;
                        }
                        MarkAnswered();
                        return result;
                    }
                    MarkAnswered(); // an error reply is still an answer
                    var e = root.GetProperty("error");
                    throw new LiascapePlayerException(Prop(e, "code") ?? "error", Prop(e, "message") ?? "", Prop(e, "hint") ?? "");
                }
            }
            catch (LiascapePlayerException) { throw; }
            catch (Exception ex)
            {
                Disconnect();
                if (ex is TimeoutException || ex.InnerException is SocketException { SocketErrorCode: SocketError.TimedOut } || ex is IOException { InnerException: SocketException { SocketErrorCode: SocketError.TimedOut } })
                {
                    Interlocked.Exchange(ref _stalledUntil, Environment.TickCount64 + StallMs);
                    // The breaker opening is the one place a stall's cause is still known — every
                    // request after it only says "not responding" (and most callers swallow those).
                    Log($"no reply to `{cmd}` within {timeoutMs} ms (waited {Environment.TickCount64 - sentAt} ms; "
                        + $"gen2 GCs meanwhile {GC.CollectionCount(2) - gen2At}, thread-pool queue {ThreadPool.PendingWorkItemCount}, "
                        + $"threads {ThreadPool.ThreadCount}) — failing requests fast for {StallMs / 1000} s");
                    throw new LiascapePlayerException("timeout", $"no reply to `{cmd}` within {timeoutMs} ms",
                        "pass a longer timeout; is the loop stalled? `liascape-player ctl probe '{\"name\":\"loop\"}'`");
                }
                throw new LiascapePlayerException("io", $"`{cmd}`: {ex.Message}", "the player went away — `liascape-player ctl hello` to check, liascape restarts it on the next switch");
            }
        }
        finally { Monitor.Exit(_cmdLock); }
    }

    // A new connection's `hello` (pid, capabilities) before `cmd`. Its error is swallowed — except a timeout: that
    // opened the breaker (the player didn't answer within the grace a starting one gets), and `cmd` must not be sent
    // into the stalled player to time out once more (a 300 ms `get` would take 2 × 300 ms).
    private void Greet(string cmd, int timeoutMs)
    {
        try { Call("hello", null, timeoutMs); }
        catch (LiascapePlayerException e) when (e.Code == "timeout")
        {
            throw new LiascapePlayerException("timeout", $"`{cmd}`: liascape-player did not answer its greeting within {timeoutMs} ms", e.Hint);
        }
        catch (LiascapePlayerException) { }
    }

    // Call that logs the error (with its hint) instead of throwing → null.
    public JsonElement? TryCall(string cmd, object? args, int timeoutMs = 2000)
    {
        try { return Call(cmd, args, timeoutMs); }
        catch (LiascapePlayerException e) { Log($"`{cmd}` failed — {e}"); return null; }
    }

    public bool SocketExists => File.Exists(SocketPath);

    // Is a player answering right now? (never spawns)
    public bool Reachable()
    {
        if (!File.Exists(SocketPath)) return false;
        try { Call("hello", null, 1000); return true; } catch (LiascapePlayerException) { return false; }
    }

    [DllImport("libc", SetLastError = true)] private static extern int kill(int pid, int sig);

    // item 5: a pid's identity — its `/proc/<pid>/exe` target (never argv/cmdline, which is
    // attacker/third-party-controlled text and proves nothing) + its `/proc/<pid>/stat` start-time
    // field (22nd, 0-based index 19 after the `)` that closes `comm`). Captured once, at the moment a
    // `hello` tells us a pid (above); re-read and compared before every signal in QuitOrKill below, so a
    // recycled pid (the liascape-player process died and the kernel handed its number to something unrelated)
    // is never signalled as if it were still ours.
    private readonly record struct ProcIdentity(string? Exe, string Start)
    {
        public static ProcIdentity? Of(int pid)
        {
            try
            {
                string? exe = null;
                try { exe = new FileInfo($"/proc/{pid}/exe").LinkTarget; } catch { }
                var stat = File.ReadAllText($"/proc/{pid}/stat");
                int close = stat.LastIndexOf(')');
                if (close < 0 || close + 2 >= stat.Length) return null;
                var fields = stat[(close + 2)..].Split(' ');
                return fields.Length > 19 && fields[19].Length > 0 ? new ProcIdentity(exe, fields[19]) : null;
            }
            catch { return null; }
        }
        // the start time alone can't survive a pid recycle (a new process always gets a new one) —
        // exe is kept for logging/diagnosis, not required for the comparison.
        public bool StillIs(int pid) => Of(pid) is { } now && now.Start == Start;
    }
    private ProcIdentity? _playerIdentity;     // the compositor's identity, captured at its `hello`
    private ProcIdentity? _supervisorIdentity; // the supervisor's, captured when its pid first appears

    // Is `pid` CURRENTLY some liascape-player process? (no prior identity to compare against — a liveness +
    // name check via `/proc/<pid>/exe`, never a cmdline substring.)
    // A rebuilt binary leaves the running one as "liascape-player (deleted)" — still the player.
    internal static bool IsPlayerProcess(int pid)
    {
        try { return Path.GetFileName(new FileInfo($"/proc/{pid}/exe").LinkTarget)?.Replace(" (deleted)", "") is "liascape-player" or ".liascape-player-wrapped"; }
        catch { return false; }
    }

    // Make sure the player is GONE — supervisor AND compositor (an upgrade, a restart):
    // `quit` over the socket first (the compositor exits 0, the supervisor classifies that as a clean
    // exit and exits too, no restart). If that didn't work, escalate against the SUPERVISOR (never the
    // compositor alone — a supervisor that's still alive treats a dead/signalled child as a crash and
    // RESTARTS it with `--restore`, which is exactly what a quit must not
    // leave behind): SIGCONT+SIGTERM it (it forwards the TERM to its child and exits cleanly), then
    // SIGKILL it (its child dies via PR_SET_PDEATHSIG) — and if the compositor pid is somehow still
    // alive a short moment later (PDEATHSIG race / unsupervised), SIGKILL it directly too. Unsupervised
    // (`--no-supervise`, SupervisorPid null): the compositor pid IS the only target throughout, same as
    // before.
    // `quitWaitMs`: how long the clean quit may take before the escalation (its final snapshot is fsync'ed —
    // seconds under I/O load); `waitMs`: each escalation step's wait.
    public void QuitOrKill(int waitMs = 1500, int? quitWaitMs = null)
    {
        int? compositor = PlayerPid;
        int? supervisor = SupervisorPid;
        var compositorId = _playerIdentity;
        var targetId = supervisor != null ? _supervisorIdentity : compositorId;
        int? target = supervisor ?? compositor; // the supervisor when one exists, else the compositor itself
        if (SocketExists) { try { Call("quit", null, QuickMs); } catch (LiascapePlayerException) { } }
        StopEvents();
        if (target is not int t) return;
        // item 5: re-check identity, not just liveness-by-name, before trusting `t` still means what it
        // meant when we recorded it (no captured identity yet, e.g. a pid learned before this build —
        // fall back to the name-only check rather than refusing to ever act).
        bool StillTarget() => targetId is { } id ? id.StillIs(t) : IsPlayerProcess(t);
        bool Gone(int ms) { var sw = Stopwatch.StartNew(); while (sw.ElapsedMilliseconds < ms) { if (!StillTarget()) return true; Thread.Sleep(25); } return !StillTarget(); }
        void FinishCompositor()
        {
            if (compositor is not int c || c == t) return;
            bool stillC = compositorId is { } cid ? cid.StillIs(c) : IsPlayerProcess(c);
            if (!stillC) return;
            kill(c, 9);
            var sw = Stopwatch.StartNew();
            while (sw.ElapsedMilliseconds < 500 && (compositorId is { } cid2 ? cid2.StillIs(c) : IsPlayerProcess(c))) Thread.Sleep(25);
        }
        if (Gone(quitWaitMs ?? waitMs)) { FinishCompositor(); return; }
        Log($"liascape-player ({(supervisor != null ? "supervisor " : "")}pid {t}) did not quit within {quitWaitMs ?? waitMs} ms — SIGTERM");
        if (StillTarget()) { kill(t, 18); kill(t, 15); } // SIGCONT, SIGTERM
        if (Gone(waitMs)) { FinishCompositor(); return; }
        Log($"liascape-player ({(supervisor != null ? "supervisor " : "")}pid {t}) ignored SIGTERM — SIGKILL");
        if (StillTarget()) kill(t, 9);
        Gone(waitMs);
        FinishCompositor();
    }

    public bool WaitForSocket(int timeoutMs)
    {
        var sw = Stopwatch.StartNew();
        do
        {
            if (Reachable()) return true;
            Thread.Sleep(50);
        } while (sw.ElapsedMilliseconds < timeoutMs);
        return false;
    }

    // ---- in-place upgrade --------------------------------------------------------------------------
    // The player outlives the backend and the app on purpose (the wallpaper keeps playing), so a rebuilt
    // or reinstalled binary never reached a running one by itself: fixes "persisted" for hours (a 13:26
    // build still running at 19:00). Stale = the running compositor isn't the build this backend starts:
    // a different file by size + mtime, read through open handles — `/proc/<pid>/exe` opens the running
    // binary even after a rebuild replaced it, and path strings can't tell (one checkout is reachable as
    // /home/… and /mnt/…/@home/…). Nix: by store path — every store file has mtime 1 — of the file the binary
    // really runs (RunsFile): LIASCAPE_PLAYER_BIN is `liascape`'s libexec symlink into the `liascape-player` package's
    // wrapProgram wrapper, while the process runs that package's `.liascape-player-wrapped` (three files, one build).
    // null = current, or unknown.
    public string? StaleReason()
    {
        if (PlayerPid is not int pid) return null;
        var bin = PlayerStatus.ResolveBinary(fresh: true);
        return bin == null ? null : StaleReasonFor(pid, bin);
    }

    // Is process `pid` running another build than `bin`? (the seam the self-test drives)
    internal static string? StaleReasonFor(int pid, string bin) =>
        RunningExe(pid)?.Exe is string exe ? StaleReasonFor(exe, $"/proc/{pid}/exe", bin) : null;

    // `exe` = the running process's exe link target, `runningPath` = a path that opens that binary
    // (`/proc/<pid>/exe` — it opens the running file even after a rebuild replaced it).
    internal static string? StaleReasonFor(string exe, string runningPath, string bin)
    {
        // what `bin` really runs (Nix's `liascape/libexec/liascape/liascape-player` is a symlink
        // into ANOTHER store path — the `liascape-player` package's wrapProgram wrapper, whose process runs its
        // `.liascape-player-wrapped`; compared by the symlink's own store root, the player the restore just
        // started reads as "out of date" and is restarted at once. Guard: the self-test's in-place upgrade section)
        var runs = RunsFile(bin);
        if (StoreRoot(exe) is string re && StoreRoot(runs) is string rb)
            return re == rb ? null : $"it runs {re}, this backend starts {rb}{(runs != bin ? $" (via {bin})" : "")}";
        if (BuildOf(runningPath) is not { } running || BuildOf(runs) is not { } wanted || running == wanted) return null;
        // settled: a copy still being written (install.sh's `install`) is never started
        if (DateTime.UtcNow - wanted.Built < TimeSpan.FromSeconds(2)) return null;
        return $"it runs {exe} (built {running.Built.ToLocalTime():yyyy-MM-dd HH:mm:ss}), this backend starts {bin} (built {wanted.Built.ToLocalTime():yyyy-MM-dd HH:mm:ss})";
    }

    // The binary `bin` really runs: its symlinks resolved, then a wrapProgram wrapper's `.<name>-wrapped` sibling (the
    // wrapper execs it — makeWrapper's naming; a re-wrapped one nests). A plain binary is itself.
    internal static string RunsFile(string bin)
    {
        static string Real(string p) { try { return new FileInfo(p).ResolveLinkTarget(returnFinalTarget: true)?.FullName ?? p; } catch { return p; } }
        var path = Real(bin);
        for (int i = 0; i < 4; i++)
        {
            var wrapped = Path.Combine(Path.GetDirectoryName(path) ?? "/", $".{Path.GetFileName(path)}-wrapped");
            if (!File.Exists(wrapped)) break;
            path = Real(wrapped);
        }
        return path;
    }

    // /nix/store/<hash>-<name> of a store path, else null
    private static string? StoreRoot(string path)
    {
        const string store = "/nix/store/";
        if (!path.StartsWith(store)) return null;
        int end = path.IndexOf('/', store.Length);
        return end < 0 ? path : path[..end];
    }

    private readonly record struct Build(long Size, DateTime Built);
    private static Build? BuildOf(string path)
    {
        try
        {
            using var h = File.OpenHandle(path, FileMode.Open, FileAccess.Read);
            return new Build(RandomAccess.GetLength(h), File.GetLastWriteTimeUtc(h));
        }
        catch { return null; }
    }

    private static (string Exe, DateTime StartedUtc)? RunningExe(int pid)
    {
        try
        {
            var exe = new FileInfo($"/proc/{pid}/exe").LinkTarget;
            return exe == null ? null : (exe, Process.GetProcessById(pid).StartTime.ToUniversalTime());
        }
        catch { return null; }
    }

    // /player-engine: which build runs (and whether it's out of date)
    public object? RunningInfo()
    {
        if (PlayerPid is not int pid || RunningExe(pid) is not var (exe, started)) return null;
        return new { pid, supervisor = SupervisorPid, exe, started = started.ToLocalTime().ToString("yyyy-MM-dd HH:mm:ss"), stale = StaleReason() };
    }

    // Restart the player onto the current binary, keeping what it shows: `quit` (it writes its final
    // snapshot) and the same `serve` arguments again + `--restore` — the same wallpaper at the same place
    // after ~0.2 s, settings re-applied by the Restarted handler. Never twice onto the same build:
    // one that still reads as stale after its upgrade (a wrapper this check can't see through) must not
    // restart the player every 10 s — a new build may try again.
    // Every wait here is on the real condition, bounded by a deadline that scales — never a fixed 3 s:
    // under I/O load the old player's clean quit took 3.1–3.3 s (its final snapshot is fsync'ed; measured
    // up to 11.8 s), the upgrade gave up on it, SIGKILLed it mid-snapshot, and the next switch fell back to
    // a plain `serve` (no --headless/--socket/--restore). Now: the old supervisor's exit (`QuitOrKill`,
    // `QuitWaitMs` — three snapshot writes at the player's own last measured write time), then the NEW
    // player's hello while the process we started lives (`StartWaitMs`). A failure leaves `_serveArgs`, so
    // the fallback (EnsureRunning) starts the same arguments + --restore.
    private string? _upgradedTo;
    public bool UpgradeInPlace(string why)
    {
        lock (_spawnLock)
        {
            if (!AutoSpawn) return false;
            var bin = PlayerStatus.ResolveBinary(fresh: true);
            if (bin == null || (SupervisorPid ?? PlayerPid) is not int src) return false;
            if ((ServeArgs(src) ?? _serveArgs?.ToList()) is not { } args) { Log($"liascape-player is out of date ({why}) but pid {src}'s `serve` arguments can't be read — not restarting it"); return false; }
            _serveArgs = [.. args];
            var target = $"{bin} {BuildOf(bin)}";
            if (target == _upgradedTo) { Log($"liascape-player still reads as out of date after upgrading it onto {bin} ({why}) — not restarting it again for this build"); return false; }
            _upgradedTo = target;
            int? old = PlayerPid;
            int quitWait = QuitWaitMs(LastSnapshotWriteMs());
            Log($"liascape-player is out of date ({why}) — restarting it onto {bin} with --restore (its clean quit may take {quitWait / 1000} s)");
            var evThread = _evThread;
            QuitOrKill(waitMs: SupervisorStopWaitMs, quitWaitMs: quitWait); // also stops the event thread
            args.Add("--restore");
            Process? p;
            BeginStarting(StartWaitMs); // requests meanwhile wait for the new player's socket + first answer
            try { p = Spawn(bin, args); }
            catch (Exception e) { EndStarting(); Fail($"could not start {bin}: {e.Message}"); return false; }
            var sw = Stopwatch.StartNew();
            bool ok = false;
            try
            {
                while (sw.ElapsedMilliseconds < StartWaitMs)
                {
                    if (Reachable() && PlayerPid != old) { ok = true; break; }
                    if (p is { HasExited: true }) break; // it gave up (or lost the instance lock) — no point waiting
                    Thread.Sleep(50);
                }
            }
            finally { EndStarting(); }
            // resubscribe at once (the old event thread must be gone first, or StartEvents keeps it)
            evThread?.Join(1000);
            if (ok) { StartEvents(); WaitSubscribed(1000); }
            string failure = p is { HasExited: true } ? $"exited {p.ExitCode}{ExitHint(p.ExitCode)}" : $"didn't answer within {StartWaitMs / 1000} s";
            Log(ok ? $"liascape-player upgraded in place: pid {old} → {PlayerPid} ({sw.ElapsedMilliseconds} ms to answer)"
                   : $"liascape-player upgrade: the new player {failure} (see ~/.cache/liascape/liascape-player-serve.log) — the next switch starts `{string.Join(" ", _serveArgs)} --restore`");
            if (!ok) Fail($"liascape-player did not come back after an in-place upgrade: it {failure}");
            return ok;
        }
    }

    // The supervisor's own stop bound (docs/player/modules/persistence.md § Supervisor: SIGTERM → its child gets STOP_WAIT 10 s,
    // then SIGKILL) + margin: the escalation steps of an upgrade's quit.
    private const int SupervisorStopWaitMs = 12_000;
    // A new player's first hello: an exec, its EGL init, a --restore (a source per output) — seconds under load.
    private const int StartWaitMs = 30_000;
    // A clean quit finishes the snapshot write in flight, then writes the final one: 3 writes at the player's
    // last measured write time (0.1–11.8 s measured under I/O load), never under 10 s or over 120 s.
    internal static int QuitWaitMs(double? lastWriteMs) => (int)Math.Clamp(10_000 + 3 * (lastWriteMs ?? 0), 10_000, 120_000);

    // the running player's last snapshot write time (`probe snapshot` `last_write_ms`), null = unknown
    private double? LastSnapshotWriteMs()
    {
        try
        {
            var r = Call("probe", new Dictionary<string, object?> { ["name"] = "snapshot" }, QuickMs);
            return r.TryGetProperty("last_write_ms", out var v) && v.ValueKind == JsonValueKind.Number ? v.GetDouble() : null;
        }
        catch (LiascapePlayerException) { return null; }
    }

    // The `serve` arguments of the player this client last talked to (its supervisor's, minus the restart
    // plumbing) — what EnsureRunning and UpgradeInPlace start when they must start one: a plain `serve`
    // lost --headless / --outputs / --socket / --ao (a failed upgrade under I/O load fell back to one).
    private List<string>? _serveArgs;
    private int? _serveArgsOf; // the pid they were read from

    // The `serve` arguments `pid` (a verified liascape-player process) was started with, minus the restart
    // plumbing the supervisor adds to its child — what an upgrade starts the new player with.
    private static List<string>? ServeArgs(int pid)
    {
        if (!IsPlayerProcess(pid)) return null;
        try { return UserServeArgs(File.ReadAllText($"/proc/{pid}/cmdline").Split('\0', StringSplitOptions.RemoveEmptyEntries).Skip(1).ToList()); }
        catch { return null; }
    }

    // `argv` (after the binary) minus the restart plumbing — `--restore`, `--supervised`, `--restarted <spec>`,
    // `--session-start` and `--switch-follows <outputs>`: a restart or an upgrade is recovery, never a session start or a
    // start for one switch. null = not a `serve`.
    internal static List<string>? UserServeArgs(IReadOnlyList<string> argv)
    {
        if (argv.Count == 0 || argv[0] != "serve") return null;
        var keep = new List<string>();
        for (int i = 0; i < argv.Count; i++)
        {
            if (argv[i] is "--restore" or "--supervised" or "--session-start") continue;
            if (argv[i] is "--restarted" or "--switch-follows") { i++; continue; }
            keep.Add(argv[i]);
        }
        return keep;
    }

    // What EnsureRunning starts: the last player's own arguments + `--restore` (it went away — recovery), else a first
    // start's defaults (+ `--restore [--session-start]` for `liascape restore` / `play`). `switchFollows`: the outputs the
    // caller switches right after (EnsureRunning): only a start with `--restore` has a wallpaper to leave unopened there.
    internal static List<string> StartArgs(IReadOnlyList<string>? known, string socket, bool defaultSocket, bool restore, bool sessionStart, string? switchFollows = null)
    {
        if (known != null) return switchFollows == null ? [.. known, "--restore"] : [.. known, "--restore", "--switch-follows", switchFollows];
        List<string> args = defaultSocket ? ["serve"] : ["serve", "--socket", socket];
        if (restore) { args.Add("--restore"); if (sessionStart) args.Add("--session-start"); }
        return args;
    }

    // `setsid [systemd-run --user --scope …] <bin> <args>` with stdio → the serve log (never a pipe: the player outlives
    // this backend — a dead pipe would turn its next stderr write into an error). Its own scope keeps it running when a
    // systemd unit the backend runs in is stopped (`UserScope`); every wrapper execs, so the returned process IS the
    // player's supervisor (its exit code, 1 = "already running").
    private static Process? Spawn(string bin, List<string> args)
    {
        var outLog = Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.UserProfile), ".cache", "liascape", "liascape-player-serve.log");
        Directory.CreateDirectory(Path.GetDirectoryName(outLog)!);
        // one log per run (the previous one kept as .1), appended to: a clear of the logs (Settings, AppOps "logs") empties
        // it in place and the player writes on at the new end
        try { if (File.Exists(outLog)) File.Move(outLog, outLog + ".1", true); } catch { }
        var psi = new ProcessStartInfo("setsid") { UseShellExecute = false };
        foreach (var a in UserScope.Prefix("liascape-player", Log)) psi.ArgumentList.Add(a);
        psi.ArgumentList.Add("sh");
        psi.ArgumentList.Add("-c");
        psi.ArgumentList.Add("exec \"$0\" \"$@\" </dev/null >>\"$LIASCAPE_SERVE_LOG\" 2>&1");
        psi.ArgumentList.Add(bin);
        foreach (var a in args) psi.ArgumentList.Add(a);
        psi.Environment["LIASCAPE_SERVE_LOG"] = outLog;
        var p = Process.Start(psi);
        Log($"started `{bin} {string.Join(" ", args)}` (pid {p?.Id})");
        return p;
    }

    // ---- lifecycle ---------------------------------------------------------------------------------
    private readonly object _spawnLock = new();

    // Connect, or `setsid liascape-player serve` (no --headless: real outputs, inheriting the session env —
    // WAYLAND_DISPLAY etc.) and wait ≤ 3 s for its socket. "Already running" counts as success: a
    // second `serve` exits 1 on the instance lock and we connect to the winner.
    public bool EnsureRunning() => EnsureRunning(restore: false, sessionStart: false);

    // `restore` — a FIRST start (no earlier player's arguments known: `liascape restore`, `play`) brings
    // back the player's snapshot (`--restore`), `sessionStart` marks it a session start (`--session-start`: each
    // restored program starts per its start mode, § Playlist start), and its first answer is waited for ≤ 30 s (a
    // restore creates a source per output first). A player that went away comes back with `--restore`, and never as a
    // session start. `switchFollows` — the outputs alias (`out:*`, `outs:<id>`) of the switch the caller sends as soon as
    // this returns: what they showed is restored but not opened beside the switch's own wallpaper, which then shows sooner.
    // The player opens it after all, and shows it, when the screen is still empty a second after the start (no switch, a slow
    // one: it goes on from there) and at once when the switch fails, is refused or resumes that very wallpaper
    // (docs/player/modules/persistence.md § Snapshot), so a caller that ends up not switching loses only that second.
    public bool EnsureRunning(bool restore, bool sessionStart, string? switchFollows = null)
    {
        if (Reachable()) { LastError = null; return true; }
        if (!AutoSpawn) return false;
        lock (_spawnLock)
        {
            if (Reachable()) { LastError = null; return true; }
            // item 4: a supervised restart briefly drops the socket (the dying child's bind + its
            // instance lock go with it; the supervisor's replacement child rebinds in ~150-260 ms,
            // measured) — a window with NO process holding the lock. If our last-known supervisor is
            // still alive, that's what's happening: wait up to 2 s for its new child instead of racing
            // it to spawn a SECOND `serve` into that gap (which would either lose the lock loudly, or —
            // worse, if it won the race — start a second, orphaned player). Only the supervisor's own
            // liveness matters here (the compositor child is, by definition, the one that's briefly gone).
            if (SupervisorPid is int sup0 && (_supervisorIdentity?.StillIs(sup0) ?? IsPlayerProcess(sup0)))
            {
                if (WaitForSocket(2000)) { LastError = null; return true; }
                Log($"liascape-player supervisor (pid {sup0}) is alive but no child answered within 2 s — falling back to a fresh spawn");
            }
            // a start that just failed isn't retried for 10 s — a broken player must not be respawned
            // on every switch attempt (the rotation's fallback retries once a second)
            if (_lastSpawnFail != 0 && Environment.TickCount64 - _lastSpawnFail < 10_000) return false;
            // alive but not answering (stopped/stalled): a second `serve` would only lose the instance lock
            if (IsStalled && SocketExists) { LastError = "liascape-player is not responding"; return false; }
            // none cached → looked for again: a binary that appeared since (a rebuild, a store path after boot) starts
            // now, and a missing one isn't a failed start (no 10 s backoff); ResolveBinary logs why, once per reason.
            // Guard: scripts/test-player-binary.sh § appears later, § missing ("logged once")
            var bin = PlayerStatus.ResolveBinary();
            if (bin == null) { LastError = PlayerStatus.UnavailableReason; return false; }
            Process? p;
            // the last player's own arguments + --restore (it went away: a failed upgrade, its supervisor gave up
            // or was killed) — the same outputs/socket/audio, showing what it showed until the switch lands (nothing, with
            // `switchFollows`); a first start: the defaults
            var args = StartArgs(_serveArgs, SocketPath, SocketPath == DefaultSocketPath(), restore, sessionStart, switchFollows);
            int waitMs = _serveArgs == null && restore ? StartWaitMs : 3000;
            // requests made meanwhile (another thread: the auto-mute monitor) wait for this player's socket and first
            // answer instead of failing — or tripping the stall breaker on a player that is only starting
            BeginStarting(waitMs);
            try
            {
                try { p = Spawn(bin, args); }
                catch (Exception e) { Fail($"could not start {bin}: {e.Message}"); return false; }
                var sw = Stopwatch.StartNew();
                while (sw.ElapsedMilliseconds < waitMs)
                {
                    if (Reachable()) { LastError = null; _lastSpawnFail = 0; return true; }
                    if (p is { HasExited: true } && p.ExitCode != 1) break; // 1 = "already running" → keep connecting
                    Thread.Sleep(10); // the first switch waits on this; a missing socket or a refused connect costs microseconds
                }
                if (Reachable()) { LastError = null; _lastSpawnFail = 0; return true; }
            }
            finally { EndStarting(); }
            string why = p is { HasExited: true }
                ? $"`liascape-player serve` exited {p.ExitCode}{ExitHint(p.ExitCode)}"
                : $"`liascape-player serve` did not open its socket within {waitMs / 1000} s";
            Fail($"{why} — see ~/.cache/liascape/liascape-player-serve.log, or run `{bin} serve` in a terminal");
            return false;
        }
    }

    // liascape-player's own exit codes (docs/player/modules/runtime.md § `serve` and its exit codes) — a
    // giving-up/unavailable state must be SURFACED (this string ends up in LastError → `/player-engine`
    // `reason` + this log line), never crash the backend.
    private static string ExitHint(int code) => code switch
    {
        1 => " (already running on this socket, or its socket/state dir is unusable — never retried)",
        2 => " (this build has no Wayland output backend yet, or bad arguments)",
        3 => " (the compositor connection was lost mid-run; a supervised run restarts from this — this one didn't, or gave up)",
        4 => " (its supervisor gave up: 5+ crashes in 60 s, or no Wayland compositor within its startup budget)",
        5 => " (no Wayland compositor available yet — EXIT_NO_COMPOSITOR; retry once the session's compositor is up)",
        _ => "",
    };

    private long _lastSpawnFail;
    private void Fail(string why) { LastError = why; _lastSpawnFail = Environment.TickCount64; Log(why); }

    // ---- events --------------------------------------------------------------------------------
    // M11 (final review): only the kinds the adapter consumes (LiascapePlayerMedia.OnEvent) — a switch's
    // terminal outcomes, and every event that changes which sources show which file (the path →
    // source-id cache: a transition scheduled/started/handed off/done/cancelled/failed/adopting an
    // output, a stop, an output's sources retired) — a handful per switch. `source.` as a whole
    // would stream every debug-level `source.position` (~10 Hz per source) to be discarded;
    // restarts are detected by `hello.pid`, not events. `source.broken` — a scene whose worker
    // crashed past its restart budget (LiascapePlayerMedia.OnEvent → PlayerHelper.OnSceneBroken);
    // `scene.vram_exceeded` — the VRAM guard stopped a scene (→ PlayerHelper.OnSceneVramStopped);
    // `scene.loudness` — a scene's loudness learned on first play (→ LiascapePlayerMedia.OnSceneLoudness: stored in
    // the index, normalization applied live). Once per scene play at most.
    // `program.` — the player's rotation (LiascapePlayerProgram's mirror; `program.current` → the UI)
    // `source.rejected` — a value the player's source refused (rare; e.g. an `af` mpv couldn't build: it plays
    // without it) → logged here, so the backend's log says why.
    // `scene.fonts` — at each scene load, the system fonts its text shows with another family (→ LiascapePlayerMedia
    // .OnSceneFonts: kept in the index for the item sidebar).
    // `scene.renderer_` — a scene's worker couldn't load the scene renderer (`_missing`: the install is broken, not the
    // scene, never marked crashed) or one loads it again (`_found`) → LiascapePlayerMedia re-reads the player's word
    // (RendererMissing).
    // `vram.held` / `vram.waiting` / `vram.released` — the low-VRAM hold took the wallpapers (what it waits for, once per
    // hold, then its numbers as they move) or let go; `vram.switched` / `vram.switch_ended` — `switch` mode put a lighter
    // item in its place, or that item is no longer what plays (VramHold).
    // `sound.heard` — "Sound from" picked another screen (→ the screens' view).
    public static readonly string[] Topics = ["transition.", "player.stopped", "source.retire", "source.ready", "source.broken", "scene.vram_exceeded", "scene.renderer_", "scene.loudness", "scene.fonts", "program.", "source.rejected", "vram.held", "vram.waiting", "vram.released", "vram.resuming", "vram.switched", "vram.switch_ended", "output.added", "output.removed", "output.changed", "sound.heard"];
    public event Action<string, JsonElement>? Event;
    // An entry of the player's outbox (`source.broken`, `scene.loudness`, `scene.vram_exceeded` — kept
    // while no backend listened), drained on every subscription: (kind, its fields, when the player recorded it). Raised
    // on the drain's thread, in seq order; the ack covers the entries before the first whose handler threw, so a handler
    // stores synchronously (and idempotently), and throws when it couldn't: the entry stays for the next subscription.
    public event Action<string, JsonElement, DateTimeOffset?>? OutboxEvent;
    // a connection reached a DIFFERENT player process than before (it restarted)
    public event Action? Restarted;
    // a connection reached a player process this client hadn't met: the first one it answers, or a restarted one. Raised
    // inside a request (its connection lock held): a handler only hands work off.
    public event Action? NewProcess;
    // the event connection's `subscribe` was acknowledged (again) — events in a reconnect gap are lost
    public event Action? Subscribed;
    // events flow now (subscribed and connected); a cache kept valid by events is only trusted then
    public bool EventsLive => _subscribed.IsSet;
    private Thread? _evThread;
    private volatile bool _evStop;
    private volatile Socket? _evSock;
    private readonly ManualResetEventSlim _subscribed = new(false);

    private readonly object _evLock = new();

    // Wakes the event thread out of its reconnect backoff (EventLoop): a player that has been gone a while leaves it
    // sleeping up to 5 s between tries, and one started again meanwhile (a Play while none ran) would switch before
    // anyone listens: its `transition.started` lost, the pages never told what plays. Guard: probe-plbar bar:playCold
    private readonly ManualResetEventSlim _evWake = new(false);

    public void StartEvents()
    {
        lock (_evLock)
        {
            if (_evThread is { IsAlive: true }) { if (!_subscribed.IsSet) _evWake.Set(); return; }
            _evStop = false;
            _evThread = new Thread(EventLoop) { IsBackground = true, Name = "liascape-player-events" };
            _evThread.Start();
        }
    }

    // true once the event connection's `subscribe` was acknowledged (events from now on are seen)
    public bool WaitSubscribed(int timeoutMs) => _subscribed.Wait(timeoutMs);

    public void StopEvents()
    {
        _evStop = true;
        _evWake.Set();
        try { _evSock?.Shutdown(SocketShutdown.Both); } catch { }
    }

    private void EventLoop()
    {
        int backoff = 250;
        while (!_evStop)
        {
            try
            {
                if (File.Exists(SocketPath))
                {
                    using var s = new Socket(AddressFamily.Unix, SocketType.Stream, ProtocolType.Unspecified);
                    s.Connect(new UnixDomainSocketEndPoint(SocketPath));
                    _evSock = s;
                    using var ns = new NetworkStream(s, ownsSocket: false);
                    using var rd = new StreamReader(ns, new UTF8Encoding(false));
                    var sub = JsonSerializer.Serialize(new { id = "sub", cmd = "subscribe", args = new { topics = Topics } });
                    s.Send(Encoding.UTF8.GetBytes(sub + "\n"));
                    string? line;
                    while (!_evStop && (line = rd.ReadLine()) != null)
                    {
                        JsonElement root;
                        try { using var doc = JsonDocument.Parse(line); root = doc.RootElement.Clone(); }
                        catch { continue; }
                        if (root.TryGetProperty("event", out var ev) && ev.ValueKind == JsonValueKind.String)
                        {
                            try { Event?.Invoke(ev.GetString()!, root); } catch (Exception e) { Log($"event handler threw: {e.Message}"); }
                        }
                        else if (root.TryGetProperty("id", out var id) && id.ValueKind == JsonValueKind.String && id.GetString() == "sub")
                        {
                            backoff = 250;
                            try { Subscribed?.Invoke(); } catch (Exception e) { Log($"subscribed handler threw: {e.Message}"); }
                            _subscribed.Set();
                            lock (_ackLock) { _drainedSeq = -1; _liveHandled.Clear(); } // live acks wait for this subscription's drain
                            var subAt = Stopwatch.StartNew();
                            _ = System.Threading.Tasks.Task.Run(() => DrainOutbox(subAt));
                            // pid / Generation after a restart — off this thread (it may wait behind a long request)
                            _ = System.Threading.Tasks.Task.Run(() => { try { Call("hello", null, 1000); } catch (LiascapePlayerException) { } });
                        }
                    }
                }
            }
            catch { }
            _subscribed.Reset();
            _evSock = null;
            _capsKnown = false; // the player went away (the request connection learns it only at its next call)
            if (_evStop) break;
            _evWake.Wait(backoff);
            _evWake.Reset();
            backoff = Math.Min(backoff * 2, 5000);
        }
    }

    // ---- the player's outbox (docs/player/modules/persistence.md § Outbox) -------------------------
    // What the backend must store happened while it wasn't listening (the app closed, a reconnect gap): the player
    // keeps those facts in `<state>/outbox.jsonl` until acked. At least once: an ack only ever covers what was stored.
    // On every subscription: read every unacked entry (pages of 500), hand each to OutboxEvent in seq order, then ack. One
    // whose handler threw (not stored: an unreadable index, a full disk) holds back no fact, only the ack: the player acks
    // by the highest seq, so it covers what came before the first of them, and the rest is read again, once per
    // subscription (never a retry of its own). Guard: player-selftest OutboxDrainAssertions
    // A live event's `outbox_seq` is acked once its store returned (OutboxHandled), and only as part of an unbroken run
    // after the last ack (AdvanceAcked): a store still running or one that threw holds everything after it back for the
    // next drain, which repeats them (the handlers are idempotent).
    private readonly object _drainLock = new(); // one drain at a time
    private readonly object _ackLock = new();   // the two below (never held across a request: the event thread takes it)
    private long _drainedSeq = -1; // the last seq acked since this subscription's drain; -1 = drain not done yet
    private readonly SortedSet<long> _liveHandled = new(); // live entries stored, not acked yet

    internal void DrainOutbox(Stopwatch subAt)
    {
        if (OutboxEvent == null) return; // nobody to hand them to: an ack would lose them
        lock (_drainLock)
        {
            long after = 0, first = 0, last = 0, held = 0; int n = 0, failed = 0; long? lost = null; string? threw = null;
            try
            {
                while (true)
                {
                    var r = Call("outbox.read", new Dictionary<string, object?> { ["after"] = after, ["limit"] = 500 });
                    if (r.TryGetProperty("dropped_before", out var db) && db.ValueKind == JsonValueKind.Number && db.TryGetInt64(out var d)) lost ??= d;
                    if (r.TryGetProperty("last_seq", out var ls) && ls.ValueKind == JsonValueKind.Number && ls.TryGetInt64(out var l)) last = l;
                    int page = 0;
                    foreach (var e in r.GetProperty("events").EnumerateArray())
                    {
                        page++;
                        long seq = e.GetProperty("seq").GetInt64();
                        var kind = e.GetProperty("kind").GetString() ?? "";
                        if (first == 0) first = seq;
                        after = seq; n++;
                        DateTimeOffset? at = e.TryGetProperty("t_wall", out var w) && w.ValueKind == JsonValueKind.String && w.TryGetDateTimeOffset(out var t) ? t : null;
                        try { OutboxEvent?.Invoke(kind, e.GetProperty("fields"), at); }
                        catch (Exception ex) { failed++; if (threw == null) { held = seq; threw = $"{kind} #{seq}: {ex.Message}"; } }
                    }
                    if (page < 500) break;
                }
                // every entry ≤ the last page's `last_seq` was handled here or acked before (or lost to the bound)
                after = threw != null ? held - 1 : Math.Max(after, last);
                if (after > 0 && (n > 0 || lost != null)) Call("outbox.ack", new Dictionary<string, object?> { ["seq"] = after });
            }
            catch (LiascapePlayerException e)
            {
                // an older player (no outbox) or one gone again: the next subscription drains
                if (e.Code != "no_such_verb") Log($"outbox: drain failed after {n} entr{(n == 1 ? "y" : "ies")} — {e}");
                return;
            }
            catch (Exception e) when (e is InvalidOperationException or KeyNotFoundException or FormatException)
            {
                Log($"outbox: an unreadable outbox.read reply after {n} entr{(n == 1 ? "y" : "ies")} — {e.Message}");
                return;
            }
            lock (_ackLock) _drainedSeq = after; // live acks go on from here, never past an entry that failed (AdvanceAcked)
            Log($"outbox: drained {n} entr{(n == 1 ? "y" : "ies")}{(n > 0 ? $" (#{first}…), acked #{after}" : "")} in {subAt.ElapsedMilliseconds} ms after subscribing"
                + (threw != null ? $" — {failed} not stored, read again at the next subscription: {threw}" : "")
                + (lost is long lb ? $" — the player dropped entries before #{lb} unacked (its bound)" : ""));
            AckHandled(); // what was stored live while this drain ran
        }
    }

    // A live event's fact is stored (its `outbox_seq`, if it has one): ack it when the run reaches it.
    public void OutboxHandled(JsonElement e)
    {
        if (!e.TryGetProperty("outbox_seq", out var o) || o.ValueKind != JsonValueKind.Number || !o.TryGetInt64(out var seq)) return;
        lock (_ackLock) _liveHandled.Add(seq);
        AckHandled();
    }

    private void AckHandled()
    {
        long ack;
        lock (_ackLock)
        {
            if (_drainedSeq < 0) return;
            ack = AdvanceAcked(_liveHandled, _drainedSeq);
            if (ack == _drainedSeq) return;
            _drainedSeq = ack;
        }
        // off the caller's thread (a request may wait behind a slow one); a lost ack is covered by the next one or drain
        _ = System.Threading.Tasks.Task.Run(() => TryCall("outbox.ack", new Dictionary<string, object?> { ["seq"] = ack }, QuickMs));
    }

    // The newest seq an ack may cover: `done` extended by the unbroken run in `handled` (which keeps only what is past it).
    internal static long AdvanceAcked(SortedSet<long> handled, long done)
    {
        handled.RemoveWhere(s => s <= done);
        while (handled.Remove(done + 1)) done++;
        return done;
    }

    private static string? Prop(JsonElement e, string name) =>
        e.ValueKind == JsonValueKind.Object && e.TryGetProperty(name, out var v) && v.ValueKind == JsonValueKind.String ? v.GetString() : null;
}
