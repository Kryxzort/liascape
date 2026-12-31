using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.IO;
using System.Linq;
using System.Threading;
using System.Threading.Tasks;

namespace Liascape.Helpers;

public static class AudioMonitor
{
    // Who auto-mutes: the player itself (the `automute` Signal, docs/player/modules/signals.md) whenever it has the
    // `automute` capability. Capability absent (the player's `LIASCAPE_PLAYER_AUTOMUTE=0`, its audio bus down) → this
    // monitor keeps the job while `serve` runs (with the app closed, nothing auto-mutes then).
    // The probe's last word (below) when it is about the same player process the shared client talks to — it follows the
    // bus every 10 s, the shared client's capabilities only its connection's `hello`; else the shared client's.
    public static bool AutoMuteInPlayer
    {
        get
        {
            var shared = Liascape.Player.LiascapePlayerClient.Shared;
            bool own = shared.HasCapability("automute");
            return _probeSaid is (int pid, bool said) && pid == shared.PlayerPid ? said : own;
        }
    }
    private static (int pid, bool said)? _probeSaid;
    // …asking the player again: `automute` comes and goes with its process and its bus. On a client of its own (same
    // socket, never spawns): this runs from the 10 s watch, and the shared client's `hello` would be the one to discover
    // a new player process — its restart handler (the settings reapply) would race the user's next request (an /apply posted
    // right after a player restart was lost, adapter IT § "a rebuilt player binary"), and a 300 ms timeout on a player
    // busy quitting opened the shared stall breaker for 3 s. The probe's breaker and restarts are its own.
    private static Liascape.Player.LiascapePlayerClient? _probe;
    private static bool AutoMuteInPlayerNow
    {
        get
        {
            var path = Liascape.Player.LiascapePlayerClient.Shared.SocketPath;
            var p = _probe;
            if (p == null || p.SocketPath != path) _probe = p = new Liascape.Player.LiascapePlayerClient(path) { AutoSpawn = false };
            bool said = p.HasCapability("automute", fresh: true);
            _probeSaid = p.PlayerPid is int pid ? (pid, said) : null;
            return said;
        }
    }

    private static readonly object _engineLock = new();
    private static bool? _engineInPlayer;
    private static volatile bool _shuttingDown;

    // `serve`: who runs auto-mute is decided at start, on an AutoMute setting and every 10 s (the upgrade watch) — a player
    // process or its bus coming or going. A handover can leave ≤ 10 s of both, which only mutes on either's word.
    public static void ReconcileEngine(bool settingChanged = false)
    {
        lock (_engineLock)
        {
            if (_shuttingDown) return; // `serve` is stopping: the 10 s watch must not start a monitor again
            var s = SettingsService.Load();
            bool inPlayer = AutoMuteInPlayerNow;
            if (inPlayer)
            {
                if (RunsHere) Stop();
                if (settingChanged || _engineInPlayer != true) Liascape.Player.LiascapePlayerMedia.ApplyAutoMuteSettings(s);
            }
            else if (s.AutoMute && (settingChanged || !RunsHere))
                Start(s.AutoMuteDelayMs, s.AutoUnmuteDelayMs, s.AutoMuteMinLevelDb, s.AutoMuteOnlyIfMprisActive);
            else if (!s.AutoMute && RunsHere)
                Stop();
            if (_engineInPlayer != inPlayer)
                Liascape.Player.LiascapePlayerClient.Log($"auto-mute engine: {(inPlayer ? "the player's Signal" : "AudioMonitor (the player has no automute capability)")}");
            _engineInPlayer = inPlayer;
        }
    }

    // `serve` is stopping (ApplicationStopping): this monitor stops for good, no reconcile starts it again.
    public static void Shutdown()
    {
        lock (_engineLock)
        {
            _shuttingDown = true;
            Stop();
        }
    }

    // `restore`, the player just started: its Signal gets the settings (its bus gets ≤ 3 s to come up). A player without
    // the capability has no auto-mute until the app opens (this monitor runs only inside `serve`).
    public static void AfterRestore(Liascape.Models.AppSettings s)
    {
        for (int i = 0; s.AutoMute && i < 30 && !AutoMuteInPlayerNow; i++) Thread.Sleep(100);
        if (AutoMuteInPlayerNow) Liascape.Player.LiascapePlayerMedia.ApplyAutoMuteSettings(s);
        else if (s.AutoMute)
            Liascape.Player.LiascapePlayerClient.Log("restore: the player has no automute capability (LIASCAPE_PLAYER_AUTOMUTE=0, or its audio bus is down) — no auto-mute until the app opens");
    }

    // 8000 Hz, 160 samples = 20ms per poll tick per stream
    private const int SampleRateHz = 8000;
    private const int ChunkSamples = 160;
    private const int ChunkBytes = ChunkSamples * sizeof(float);
    private const int MsPerTick = ChunkSamples * 1000 / SampleRateHz;

    private static CancellationTokenSource? _cts;
    private static volatile bool _isMuted;
    public static bool IsMuted => _isMuted;
    // this process runs the monitor itself (a `serve` backend with AutoMute on)
    public static bool RunsHere => _cts != null;
    // The foreign streams above the threshold now, counted per `Start`: a monitor of the run before it takes its own back a
    // moment after the stop, and from a shared count that left −1, so one playing app never got it above 0.
    // Guard: player-selftest AudioMonitorAssertions
    private sealed class Above { public int Count; }
    private static volatile bool _onlyIfMprisActive;

    public static void Start(int muteDelayMs, int unmuteDelayMs, double thresholdDb, bool onlyIfMprisActive = false)
    {
        Stop();
        _onlyIfMprisActive = onlyIfMprisActive;
        _cts = new CancellationTokenSource();
        var ct = _cts.Token;
        var above = new Above();
        Task.Run(() => WatchStreamsAsync(thresholdDb, above, ct));
        Task.Run(() => WatchMuteAsync(muteDelayMs, unmuteDelayMs, above, ct));
    }

    public static void Stop()
    {
        _cts?.Cancel();
        _cts?.Dispose();
        _cts = null;
        if (_isMuted)
        {
            PlayerHelper.SetMute(false);
            _isMuted = false;
        }
    }

    // One watched sink-input: its parec monitor runs from the stream's first event (parec needs ~65-76 ms to its
    // first chunk, so it warms up meanwhile), but its level COUNTS only once the stream is classified foreign.
    private sealed class StreamWatch(CancellationTokenSource cts)
    {
        public readonly CancellationTokenSource Cts = cts;
        public volatile bool Foreign;
    }

    // The sound server restarts (`pulseaudio -k`, an update, a crash) and `pactl subscribe` ends with it: watched again once
    // it is back, tried at growing gaps while it isn't. Guard: player-selftest AudioMonitorAssertions
    private const int RetryMinMs = 1000, RetryMaxMs = 10_000;
    private static async Task WatchStreamsAsync(double thresholdDb, Above above, CancellationToken ct)
    {
        int waitMs = RetryMinMs;
        while (!ct.IsCancellationRequested)
        {
            long since = Environment.TickCount64;
            if (!await WatchServerAsync(thresholdDb, above, ct)) return;
            if (Environment.TickCount64 - since > RetryMaxMs) waitMs = RetryMinMs; // it ran: a restart, not a missing server
            await Task.Delay(waitMs, ct);
            waitMs = Math.Min(waitMs * 2, RetryMaxMs);
        }
    }

    // Watches pactl subscribe and maintains one parec --monitor-stream per foreign (not-ours) stream, until the sound server
    // goes or `ct`. false: there is no pactl.
    // Classify-then-count: a stream's level never counts before `ClassifyAsync` says it isn't ours, and a stream
    // classified ours is remembered until its `remove` — its later `change` events (uncork, relink, a volume or
    // property change) never open another window. Counting a new stream at once and checking it later (or re-adding
    // an already-checked own stream on `change`) lets each switch's incoming source (liascape-player's mpv
    // `liascape-player` / scene worker `liascape-player-scene.<id>` stream, ramping in at −62 dB > the −70 dB
    // threshold) auto-mute the wallpaper for a hitch — for the whole unmute delay when > 0.
    private static async Task<bool> WatchServerAsync(double thresholdDb, Above above, CancellationToken ct)
    {
        var watches = new Dictionary<uint, StreamWatch>();
        var own = new HashSet<uint>();   // classified ours; forgotten at `remove` (a sink-input index can be reused)
        var gate = new object();

        static void Drop(StreamWatch w)
        {
            w.Cts.Cancel();
            w.Cts.Dispose();
        }

        void OnStream(uint id, bool? knownForeign = null)
        {
            StreamWatch w;
            lock (gate)
            {
                if (own.Contains(id) || watches.ContainsKey(id)) return;
                w = new StreamWatch(CancellationTokenSource.CreateLinkedTokenSource(ct)) { Foreign = knownForeign == true };
                watches[id] = w;
            }
            var token = w.Cts.Token;
            _ = Task.Run(() => MonitorStreamAsync(id, thresholdDb, w, above, token));
            if (knownForeign == true) return;
            _ = Task.Run(async () =>
            {
                try
                {
                    // a stream not listed yet (its event raced the listing) is asked again a few times, never counted
                    for (int attempt = 0; attempt < 4; attempt++)
                    {
                        if (attempt > 0) await Task.Delay(50, token);
                        var verdict = await ClassifyAsync(id, token);
                        if (verdict == null) continue;
                        lock (gate)
                        {
                            if (!watches.TryGetValue(id, out var cur) || cur != w) return;   // removed meanwhile
                            if (verdict == true) { w.Foreign = true; return; }
                            watches.Remove(id);
                            own.Add(id);
                        }
                        Drop(w);
                        return;
                    }
                    lock (gate) { if (watches.TryGetValue(id, out var cur) && cur == w) watches.Remove(id); else return; }
                    Drop(w);   // never listed: gone before it could be judged
                }
                catch (OperationCanceledException) { }
                catch (ObjectDisposedException) { }   // removed (cancelled + disposed) mid-classification
            });
        }

        void OnRemove(uint id)
        {
            StreamWatch? w;
            lock (gate)
            {
                own.Remove(id);
                if (!watches.Remove(id, out w)) return;
            }
            Drop(w);
        }

        // Initial reconciliation for streams already active before we started
        var (listed, foreign) = await ListStreamsAsync(ct);
        foreach (var id in listed)
        {
            if (foreign.Contains(id)) OnStream(id, knownForeign: true);
            else lock (gate) own.Add(id);
        }

        var proc = Tool("pactl", "subscribe");
        if (proc == null) return false;

        try
        {
            while (true)
            {
                var line = await proc.StandardOutput.ReadLineAsync(ct);
                if (line == null) break;
                if (!line.Contains("sink-input")) continue;

                if ((line.Contains("'new'") || line.Contains("'change'")) && TryParseStreamId(line, out uint newId))
                    OnStream(newId);
                else if (line.Contains("'remove'") && TryParseStreamId(line, out uint removeId))
                    OnRemove(removeId);
            }
        }
        catch (OperationCanceledException) { }
        finally
        {
            List<StreamWatch> left;
            lock (gate) { left = [.. watches.Values]; watches.Clear(); own.Clear(); }
            foreach (var w in left) Drop(w);
            try { proc.Kill(); } catch { }
            proc.Dispose();
        }
        return true;
    }

    // true = foreign (counts), false = ours (never counts), null = not listed (yet).
    private static async Task<bool?> ClassifyAsync(uint id, CancellationToken ct)
    {
        var (listed, foreign) = await ListStreamsAsync(ct);
        return !listed.Contains(id) ? null : foreign.Contains(id);
    }

    // Monitors a single stream's actual audio level via parec --monitor-stream.
    // Its level counts toward `above` only while `watch.Foreign` (classified not ours).
    private static async Task MonitorStreamAsync(uint streamId, double thresholdDb, StreamWatch watch, Above above, CancellationToken ct)
    {
        // --latency-msec=10, a small fragment: parec's default buffering held the first data back ~2 s (measured 2023 ms →
        // 65 ms first byte, 76 ms first 20 ms chunk — scripts/measure-automute-latency.py), so auto-mute reacted ~2 s late
        // to every new stream. Only this monitor's own record stream is affected.
        var proc = Tool("parec", $"--monitor-stream={streamId}", "--format=float32le", "--channels=1", $"--rate={SampleRateHz}", "--raw",
            "--latency-msec=10");
        if (proc == null) return;

        bool isAbove = false;
        var buffer = new byte[ChunkBytes];

        try
        {
            var stream = proc.StandardOutput.BaseStream;
            while (!ct.IsCancellationRequested)
            {
                int filled = 0;
                while (filled < ChunkBytes)
                {
                    int n = await stream.ReadAsync(buffer.AsMemory(filled), ct);
                    if (n == 0) return;
                    filled += n;
                }

                float peak = 0;
                for (int i = 0; i < ChunkBytes; i += sizeof(float))
                {
                    float s = MathF.Abs(BitConverter.ToSingle(buffer, i));
                    if (s > peak) peak = s;
                }
                double db = peak > 1e-9f ? 20.0 * Math.Log10(peak) : -100.0;
                bool nowAbove = watch.Foreign && db > thresholdDb;

                if (nowAbove && !isAbove) { Interlocked.Increment(ref above.Count); isAbove = true; }
                else if (!nowAbove && isAbove) { Interlocked.Decrement(ref above.Count); isAbove = false; }
            }
        }
        catch (OperationCanceledException) { }
        finally
        {
            if (isAbove) Interlocked.Decrement(ref above.Count);
            try { proc.Kill(); } catch { }
            proc.Dispose();
        }
    }

    // Polls `above` every 20ms and applies mute/unmute with configured delays.
    private static async Task WatchMuteAsync(int muteDelayMs, int unmuteDelayMs, Above above, CancellationToken ct)
    {
        int muteTicksNeeded = Math.Max(1, muteDelayMs / MsPerTick);
        int unmuteTicksNeeded = Math.Max(1, unmuteDelayMs / MsPerTick);
        int aboveCount = 0;
        int belowCount = 0;
        bool wasPlaying = PlayerHelper.IsPlaying;

        while (!ct.IsCancellationRequested)
        {
            await Task.Delay(MsPerTick, ct);

            bool isPlaying = PlayerHelper.IsPlaying;
            if (isPlaying && !wasPlaying && _isMuted)
                PlayerHelper.SetMute(true);
            wasPlaying = isPlaying;

            bool hasAudio = Volatile.Read(ref above.Count) > 0;

            if (hasAudio && !_isMuted)
            {
                aboveCount++;
                belowCount = 0;
                if (aboveCount >= muteTicksNeeded)
                {
                    if (!_onlyIfMprisActive || await IsAnyMprisPlayerActiveAsync(ct))
                    {
                        PlayerHelper.SetMute(true);
                        _isMuted = true;
                    }
                    aboveCount = 0;
                }
            }
            else if (!hasAudio && _isMuted)
            {
                belowCount++;
                aboveCount = 0;
                if (belowCount >= unmuteTicksNeeded)
                {
                    PlayerHelper.SetMute(false);
                    _isMuted = false;
                    belowCount = 0;
                }
            }
            else
            {
                aboveCount = 0;
                belowCount = 0;
            }
        }
    }

    // One of the tools this monitor hears through (pactl, parec, playerctl), its output for the caller to read; null when it
    // can't start (not installed)
    private static Process? Tool(string file, params string[] args)
    {
        var start = new ProcessStartInfo(file, args) { RedirectStandardOutput = true, RedirectStandardError = true };
        try { return Process.Start(start); }
        catch { return null; }
    }

    private static async Task<bool> IsAnyMprisPlayerActiveAsync(CancellationToken ct = default)
    {
        try
        {
            // every player's status, a line each: without `-a` it is the first player's alone, a paused browser tab's while another
            // one plays. Guard: player-selftest AudioMonitorAssertions
            using var proc = Tool("playerctl", "-a", "status");
            if (proc == null) return false;
            using var cts = new CancellationTokenSource(500);
            using var linked = CancellationTokenSource.CreateLinkedTokenSource(ct, cts.Token);
            try
            {
                var stdoutTask = proc.StandardOutput.ReadToEndAsync(linked.Token);
                var stderrTask = proc.StandardError.ReadToEndAsync(linked.Token);
                await proc.WaitForExitAsync(linked.Token);
                var output = (await stdoutTask).Trim();
                return output
                    .Split(['\r', '\n'], StringSplitOptions.RemoveEmptyEntries)
                    .Any(line => string.Equals(line.Trim(), "Playing", StringComparison.OrdinalIgnoreCase));
            }
            catch (OperationCanceledException)
            {
                try { proc.Kill(); } catch { }
                return false;
            }
        }
        catch { return false; }
    }

    // Every listed sink-input + the foreign ones among them (one `pactl list sink-inputs`; liascape-player's ownership
    // filter — itself a `pactl list short sinks` + maybe a `hello` — built concurrently, so classifying costs one round
    // trip, inside parec's own start-up).
    private static async Task<(HashSet<uint> listed, HashSet<uint> foreign)> ListStreamsAsync(CancellationToken ct)
    {
        // liascape-player: its own streams are excluded by OWNERSHIP (pid / bus node / bus sink / name)
        var isOwnTask = Task.Run<Func<string, bool>?>(Liascape.Player.LiascapePlayerMedia.OwnStreamFilter, ct);
        var inputs = await ChildProcess.RunAsync("pactl", ["list", "sink-inputs"], TimeSpan.FromSeconds(5), ct);
        if (inputs.Exit == null) return ([], []);
        Func<string, bool>? isOwn;
        try { isOwn = await isOwnTask; } catch (OperationCanceledException) { throw; } catch { isOwn = null; }
        return ParseStreams(inputs.Out, isOwn);
    }

    internal static (HashSet<uint> listed, HashSet<uint> foreign) ParseStreams(string output, Func<string, bool>? isOwn = null)
    {
        var listed = new HashSet<uint>();
        var result = new HashSet<uint>();
        var blocks = output.Split("Sink Input #", StringSplitOptions.RemoveEmptyEntries);
        foreach (var block in blocks)
        {
            if (!uint.TryParse(block.Split('\n')[0].Trim(), out uint blockId)) continue;
            listed.Add(blockId);
            if (isOwn != null && isOwn(block)) continue;
            result.Add(blockId);
        }
        return (listed, result);
    }

    // Parses "Event 'new' on sink-input #42" → 42
    private static bool TryParseStreamId(string line, out uint id)
    {
        var hashIdx = line.LastIndexOf('#');
        if (hashIdx >= 0 && uint.TryParse(line.AsSpan(hashIdx + 1).Trim(), out id))
            return true;
        id = 0;
        return false;
    }
}
