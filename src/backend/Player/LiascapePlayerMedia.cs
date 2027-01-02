using System;
using System.Collections.Concurrent;
using System.Collections.Generic;
using System.Diagnostics;
using System.IO;
using System.Linq;
using System.Runtime.CompilerServices;
using System.Text.Json;
using System.Threading;
using System.Threading.Tasks;
using Liascape.Helpers;
using Liascape.Models;

namespace Liascape.Player;

// The media primitives PlayerHelper dispatches to (.claude/rules/backend/player-adapter.md). Everything is "the same wallpaper on every output" (out:*):
// a switch is ONE `transition` request (a cut when transitions are off); every setting reaches the live
// sources through ONE resolver (`ResolveNow`, "the effective-settings resolver" below): each live source
// — on screen, either side of an effect, a pending B — gets ITS OWN item's effective value, diffed
// against what it runs; layer settings (fit) go to `lay:*:main`.
public static class LiascapePlayerMedia
{
    private static LiascapePlayerClient? _hooked;
    private static readonly object _hookLock = new();

    internal static LiascapePlayerClient C
    {
        get
        {
            var c = LiascapePlayerClient.Shared;
            lock (_hookLock)
            {
                if (!ReferenceEquals(c, _hooked))
                {
                    c.Event += OnEvent;
                    c.Restarted += OnRestarted;
                    c.Recovered += OnRecovered;
                    c.Subscribed += () => { _openedAt.Clear(); InvalidateSources(); _ = LiascapePlayerScreens.Sync(); }; // events in the reconnect gap are lost (bar the outbox's): an output plugged in meanwhile too
                    c.OutboxEvent += OnOutboxEvent;
                    c.RendererMissingChanged += OnRendererMissing;
                    c.VramHoldChanged += OnVramHold;
                    // every player process met: the playlists renamed while none ran, or that a crash lost
                    c.NewProcess += () => QueueEssential(() => LiascapePlayerProgram.SendMoves(c));
                    c.NewProcess += () =>
                    {
                        if (c.Generation != 1) return; // a restart: OnRestarted
                        QueueEssential(LiascapePlayerProgram.RetryLostDestroy); // a rotation ended while none ran
                        LiascapePlayerProgram.FirstMet(c);
                    };
                    _hooked = c;
                }
            }
            return c;
        }
    }

    // The event handlers on the shared client — before anything subscribes it (PlayerProgram.Sync at serve start):
    // an event or an outbox drain with no handler would be lost.
    internal static void Hook() => _ = C;

    // ---- the command queue: every liascape-player MUTATION from PlayerHelper runs here ------------------
    // PlayerHelper calls its primitives while holding its _lock; nothing under that lock may wait on the
    // player (a stalled one would stall volume/speed/pause/tick). So switches, stop and property sets
    // are queued — one ordered worker, FIFO, off every caller's thread — and return at once. Queries stay
    // synchronous with LiascapePlayerClient.QuickMs (≤ 300 ms, then the stall breaker fails them fast). Every
    // queued command's OWN player.Call also uses QuickMs (item 6) — a queued set is a single property
    // write, not worth 2000 ms; keeping it quick means a backlog (a stalled player) drains fast instead
    // of each item eating the full default timeout one after another.
    //
    // Three kinds of command (speed storm: a slider's newest value was dropped at the cap):
    // - ESSENTIAL (`QueueEssential`) — a switch, stop, new session, pause toggle, upgrade: user intent,
    //   never dropped, and a BARRIER: nothing is ever coalesced or reordered across one.
    // - COALESCIBLE (`QueueSet`, keyed by target + property, e.g. `set:gain.user`, `preview:speed:<paths>`)
    //   — a pure overwrite whose newest value is the one that matters (a slider, a global setting, a
    //   per-item override re-read at run time). A new one REMOVES a still-pending one with the same key
    //   enqueued since the last barrier and takes its place at the tail: the run keeps every other
    //   command in its order and only loses a write that a later write of the same targets overwrites
    //   anyway — so the final state is exactly what the full sequence would leave, and a burst holds ONE
    //   pending command per key, however long the player stalls. A coalesced command is admitted even at
    //   the cap (it doesn't grow the queue).
    // - BATCHED (`QueueBatch`, keyed by kind, with a MEMBER — an item path): a coalescible pass whose
    //   targets are a set of items (`override` — /library/volume|speed; `sceneloudness`): a new member
    //   joins the pending batch of its key (since the last barrier), which moves to the tail like a
    //   replaced set, and the pass runs ONCE over every member. One key per item (`override:<path>`)
    //   would not do: clearing 315 items' overrides queues 315 passes, reaches the cap with the player
    //   answering in ms, and drops an item's pass (any item's: the playing one's too). Guard: the
    //   self-test's speed storm section.
    // - anything else (`Queue`) — unknown semantics, so a barrier for coalescing, and refused at the cap.
    // The cap still bounds memory: at MaxQueueDepth a command that can't coalesce and isn't
    // essential is logged and dropped. ReapplyAll re-applies settings when a stalled player answers again.
    private static readonly object _qLock = new();

    private sealed class QItem
    {
        public required Action Run;          // never throws (wrapped at enqueue)
        public string? Key;                  // non-null = coalescible
        public bool Essential;
        public readonly TaskCompletionSource Done = new(TaskCreationOptions.RunContinuationsAsynchronously);
        public List<TaskCompletionSource>? Replaced; // completions of the pending items this one superseded
        public HashSet<string>? Members;     // a batch's items (QueueBatch): a replaced batch's members join this one
        public string? Caller;               // a barrier's origin (CallerMemberName) — the cap's histogram
        public bool Barrier => Key == null;
        // what the cap's log counts it as: a key without its item paths (`preview:speed:/a,/b` → `preview:speed`)
        public string Kind => Key == null ? (Essential ? "essential:" : "barrier:") + (Caller ?? "?")
            : string.Join(':', Key.Split(':').TakeWhile(x => x.Length > 0 && x[0] != '/' && x[0] != '<'));
    }

    private static readonly LinkedList<QItem> _pending = new();
    private static QItem? _running;   // the command the worker is executing now (null = idle)
    private static bool _worker;      // a worker loop is scheduled or running

    // item 6: a hard cap on how many commands may be in flight (queued + currently running) at once.
    public const int MaxQueueDepth = 256;
    public static int QueueDepth { get { lock (_qLock) return _pending.Count + (_running != null ? 1 : 0); } }
    private static int _coalesced;
    // how many pending commands a newer one with the same key replaced — self-test evidence
    public static int Coalesced => Volatile.Read(ref _coalesced);

    public static Task<T> Queue<T>(Func<T> f, [CallerMemberName] string? caller = null)
    {
        var res = new TaskCompletionSource<T>(TaskCreationOptions.RunContinuationsAsynchronously);
        return Enqueue(Wrap(() => res.TrySetResult(f()), () => res.TrySetResult(default!)), key: null, essential: false, caller)
            ? res.Task : Task.FromResult(default(T)!);
    }

    public static Task Queue(Action a, [CallerMemberName] string? caller = null) => Queue<bool>(() => { a(); return true; }, caller);

    // A switch or a stop is user intent, not a coalescible property write: it is never dropped at the
    // cap (it still counts toward the depth) and nothing coalesces across it.
    public static Task QueueEssential(Action a, [CallerMemberName] string? caller = null) => QueueEssential<bool>(() => { a(); return true; }, caller);

    public static Task<T> QueueEssential<T>(Func<T> f, [CallerMemberName] string? caller = null)
    {
        var res = new TaskCompletionSource<T>(TaskCreationOptions.RunContinuationsAsynchronously);
        Enqueue(Wrap(() => res.TrySetResult(f()), () => res.TrySetResult(default!)), key: null, essential: true, caller);
        return res.Task;
    }

    // A coalescible overwrite, keyed by its target + property. Completes when it — or the newer
    // command with its key that replaced it — has run.
    public static Task QueueSet(string key, Action a)
    {
        var it = MakeItem(Wrap(a, () => { }), key, essential: false);
        return Admit(it) ? it.Done.Task : Task.CompletedTask;
    }

    // A coalescible pass over a SET of items (`member` = an item's full path): joins the pending batch of
    // `key` since the last barrier (that batch's members + this one, at the tail — a replaced set's rule),
    // and `run` gets every member once, when it runs (each pass re-reads its inputs then). So a loop over
    // every item (the storm's 315 `/library/speed`) is ONE pending command, not one per item.
    public static Task QueueBatch(string key, string member, Action<IReadOnlyCollection<string>> run)
    {
        var members = new HashSet<string>(StringComparer.Ordinal) { member };
        var it = MakeItem(Wrap(() => { string[] m; lock (_qLock) m = [.. members]; run(m); }, () => { }), key, essential: false);
        it.Members = members;
        return Admit(it) ? it.Done.Task : Task.CompletedTask;
    }

    private static Action Wrap(Action run, Action onThrow) => () =>
    {
        try { run(); }
        catch (Exception e) { LiascapePlayerClient.Log($"queued liascape-player command threw: {e.GetBaseException().Message}"); onThrow(); }
    };

    private static QItem MakeItem(Action run, string? key, bool essential, string? caller = null) =>
        new() { Run = run, Key = key, Essential = essential, Caller = caller };

    private static bool Enqueue(Action run, string? key, bool essential, string? caller) => Admit(MakeItem(run, key, essential, caller));

    // the cap: drops counted, the pending kinds logged at most every CapLogEveryMs (what filled it — a
    // bare "dropping a queued command" can't tell which)
    private const long CapLogEveryMs = 5000;
    private static long _capLoggedAt = -CapLogEveryMs;
    private static long _runningSince;
    private static int _capDrops;
    public static int CapDrops => Volatile.Read(ref _capDrops); // self-test / IT evidence
    public static string? LastCapHistogram { get; private set; }

    // Under _qLock.
    private static string CapHistogram()
    {
        var kinds = _pending.GroupBy(x => x.Kind).Select(g => (kind: g.Key, n: g.Count(), keys: g.Select(x => x.Key ?? "").Distinct().Count()))
            .OrderByDescending(x => x.n).ToList();
        var top = string.Join(", ", kinds.Take(12).Select(x => $"{x.kind} ×{x.n}" + (x.keys > 1 ? $" ({x.keys} keys)" : "")));
        if (kinds.Count > 12) top += $", +{kinds.Count - 12} kinds";
        var run = _running is { } r ? $"{r.Kind} for {Math.Max(0, Environment.TickCount64 - _runningSince)} ms" : "nothing";
        return $"pending {_pending.Count}: {top}; running {run}";
    }

    private static bool Admit(QItem it)
    {
        lock (_qLock)
        {
            bool replaced = false;
            if (it.Key != null)
                for (var n = _pending.Last; n != null; n = n.Previous)
                {
                    if (n.Value.Barrier) break;              // never coalesce across a barrier
                    if (n.Value.Key != it.Key) continue;
                    _pending.Remove(n);
                    if (it.Members != null && n.Value.Members != null) it.Members.UnionWith(n.Value.Members); // a batch keeps every member
                    (it.Replaced ??= []).Add(n.Value.Done);
                    if (n.Value.Replaced != null) it.Replaced.AddRange(n.Value.Replaced);
                    replaced = true;
                    Interlocked.Increment(ref _coalesced);
                    break;                                   // at most one pending per key per run
                }
            if (!replaced && !it.Essential && _pending.Count + (_running != null ? 1 : 0) >= MaxQueueDepth)
            {
                Interlocked.Increment(ref _capDrops);
                long nowMs = Environment.TickCount64;
                LastCapHistogram = CapHistogram(); // O(depth), only on a drop
                if (nowMs - _capLoggedAt >= CapLogEveryMs)
                {
                    _capLoggedAt = nowMs;
                    LiascapePlayerClient.Log($"liascape-player command queue at its cap ({MaxQueueDepth}, a stalled/overloaded player) — dropping {it.Kind}; {LastCapHistogram} ({CapDrops} dropped so far)");
                }
                else LiascapePlayerClient.Log($"liascape-player command queue at its cap ({MaxQueueDepth}) — dropping {it.Kind}");
                return false;
            }
            _pending.AddLast(it);
            if (!_worker) { _worker = true; ThreadPool.UnsafeQueueUserWorkItem(_ => Worker(), null); }
            return true;
        }
    }

    // ONE ordered worker: runs the pending commands in order, then exits (the next Admit starts it again).
    private static void Worker()
    {
        while (true)
        {
            QItem it;
            lock (_qLock)
            {
                if (_pending.First is not { } first) { _running = null; _worker = false; return; }
                _pending.RemoveFirst();
                it = first.Value;
                _running = it;
                _runningSince = Environment.TickCount64;
            }
            try { it.Run(); } catch { } // Run is wrapped; belt and braces — the worker must never die
            lock (_qLock) _running = null;
            it.Done.TrySetResult();
            if (it.Replaced != null) foreach (var r in it.Replaced) r.TrySetResult();
        }
    }

    // completes when everything queued so far has run (a pending command that gets replaced later
    // completes with its replacement — never earlier than its own place in the order)
    public static Task Drain()
    {
        lock (_qLock) return (_pending.Last?.Value ?? _running)?.Done.Task ?? Task.CompletedTask;
    }

    // completes with the switch's corr, or null when the player didn't take it (a restore reports that)
    public static Task<string?> QueueSwitch(string path, AppSettings s, TransitionService.Config? tcfg, string target = "all") =>
        QueueEssential(() => Switch(path, s, tcfg, target));

    public static void QueueStop() => QueueEssential(Stop);

    // ---- scene frame rate ----------------------------------------------------------------------------
    // a compositor's connector name as liascape-player names its output: `.`/`:`/`*`/whitespace → `-` (wl.rs `output_name`)
    internal static string OutputName(string n) =>
        new(n.Trim().Select(c => c is '.' or ':' or '*' || char.IsWhiteSpace(c) ? '-' : c).ToArray());

    // The global "Scene frame rate" changed: onto every screen without its own (LiascapePlayerScreens.PutSceneFps; every
    // screen sync does it too: a screen's own changed, a screen plugged in, a new player)
    public static void QueueSceneFps() => QueueSet("scene_fps:all", () => LiascapePlayerScreens.SceneFpsNow(C));

    private static int _propsGen = -1;

    // A new player's VRAM sample runs off its loop (`health.vram` `ok: null` until it's in): asked again this often, this
    // many times, until it carries the card's total
    internal const int VramLearnTries = 40, VramLearnEveryMs = 250;

    // The card's VRAM total for the cap's bound (PlayerStatus.NoteVramTotal), from the player's health; while that sample
    // is still running, asked again a little later on the queue, so the playing wallpaper's guard gets the bound without
    // Settings being opened. No measurement (`ok: false`) ends it: 65536 stays the bound. `later` runs the next try (the
    // selftest runs it at once).
    // Guard: player-selftest VramLearnAssertions
    internal static void LearnVramTotal(Func<JsonElement?> health, int triesLeft, Action<Action> later, Func<AppSettings>? settings = null)
    {
        if (PlayerStatus.VramTotalMib != null || triesLeft <= 0) return;
        var h = health();
        if (PlayerStatus.VramTotalOf(h) != null) { PlayerStatus.NoteVramTotal(h, settings); return; }
        if (PlayerStatus.VramPending(h)) later(() => LearnVramTotal(health, triesLeft - 1, later, settings));
    }

    // the player-level settings (GPU / VRAM, cover, auto-mute) onto this player process (a fresh player starts at its own
    // defaults); the scene frame rates come with the screen sync that follows
    // `held`: the player's node in its `state`: only what differs from it is set.
    private static void AssertPlayerProps(LiascapePlayerClient client, AppSettings s, JsonElement? held = null)
    {
        void Put(string prop, object v)
        {
            if (held is { } h && h.TryGetProperty(prop, out var have) && JsonSame(have, JsonSerializer.SerializeToElement(v))) return;
            SetPlayerProp(client, prop, v);
        }
        if (PlayerStatus.VramTotalMib == null) // the cap's bound (GpuProps)
            LearnVramTotal(() => client.Health().Health, VramLearnTries, next => _ = Task.Delay(VramLearnEveryMs).ContinueWith(_ => QueueSet("vram-total", next)));
        foreach (var (prop, v) in GpuProps(s)) Put(prop, v);
        Put("pause_when_covered", AppSettings.CoverMode(s.PauseWhenCovered));
        if (AudioMonitor.AutoMuteInPlayer) foreach (var (prop, v) in AutoMuteProps(s)) Put(prop, v);
        _propsGen = client.Generation;
    }

    // ---- scene GPU budget + VRAM ---------------------------------------------------------------------
    // Five player-level props, all live (docs/player/modules/scene-gpu-budget.md, scene-worker.md § The spare worker):
    // `player.scene_throttle` ← AutoThrottleScenes, `player.scene_vram_limit_mib` ← SceneVramLimitMib while
    // LimitVramPerScene (else 0 = off), `player.scene_vram_stop_shows` ← SceneVramStopShows,
    // `player.vram_low_mode` ← VramLowMode, `player.scene_spare` ← SceneSpareWorker while AllowScenes (turning scenes
    // off reaps the spare). `/settings` diffs prev → cur (coalescible per prop, `player:<prop>`); a new player process
    // gets every one (`AssertPlayerProps`).
    // The cap never goes above the card's VRAM (`PlayerStatus.VramCapMax`: its total, else 65536 while unknown); the setting
    // keeps a larger saved value.
    public static IReadOnlyList<(string prop, object value)> GpuProps(AppSettings s) => GpuProps(s, PlayerStatus.VramTotalMib);

    public static IReadOnlyList<(string prop, object value)> GpuProps(AppSettings s, int? vramTotalMib) =>
    [
        ("scene_throttle", s.AutoThrottleScenes),
        ("scene_vram_limit_mib", s.LimitVramPerScene ? (double)Math.Min(s.SceneVramLimitMib, vramTotalMib ?? PlayerStatus.VramCapUnknownMax) : 0.0),
        ("scene_vram_stop_shows", s.SceneVramStopShows),
        ("vram_low_mode", s.VramLowMode),
        ("scene_spare", s.SceneSpareWorker && s.AllowScenes),
    ];

    // Each changed prop's value is worked out when its set runs, from `cur` and the VRAM total known then: a total learned
    // after this edit was queued still bounds it.
    public static void ApplyGpuSettings(AppSettings prev, AppSettings cur)
    {
        var had = GpuProps(prev);
        foreach (var (prop, v) in GpuProps(cur))
            if (!Equals(had.First(h => h.prop == prop).value, v)) QueuePlayerProp(prop, () => GpuProp(cur, prop));
    }

    private static object GpuProp(AppSettings s, string prop) => GpuProps(s).First(p => p.prop == prop).value;

    // The VRAM total just learned (PlayerStatus.NoteVramTotal): the guard again, from the settings as they are when it runs.
    // Same key as a settings edit's set, so whichever is queued last runs, and both read the newest settings and total.
    public static void ReassertVramCap(Func<AppSettings> settings) =>
        QueuePlayerProp("scene_vram_limit_mib", () => GpuProp(settings(), "scene_vram_limit_mib"));

    // Pause when covered: `player.pause_when_covered` ← PauseWhenCovered, live (coalescible per prop); a new
    // player process gets it from AssertPlayerProps (the prop's own default is off).
    public static void ApplyCoverSetting(AppSettings prev, AppSettings cur)
    {
        if (AppSettings.CoverMode(prev.PauseWhenCovered) != AppSettings.CoverMode(cur.PauseWhenCovered))
            QueuePlayerProp("pause_when_covered", AppSettings.CoverMode(cur.PauseWhenCovered));
    }

    // The in-player auto-mute (behind AudioMonitor.AutoMuteInPlayer): the AutoMute settings → the player's
    // five props, live (coalescible per prop); a new player process gets them from AssertPlayerProps. The player keeps them in
    // its snapshot, so they hold with the app closed and across a crash restart.
    public static IReadOnlyList<(string prop, object value)> AutoMuteProps(AppSettings s) =>
    [
        ("automute", s.AutoMute),
        ("automute_delay_ms", (double)s.AutoMuteDelayMs),
        ("autounmute_delay_ms", (double)s.AutoUnmuteDelayMs),
        ("automute_min_level_db", s.AutoMuteMinLevelDb),
        ("automute_only_if_mpris", s.AutoMuteOnlyIfMprisActive),
    ];

    public static void ApplyAutoMuteSettings(AppSettings s)
    {
        foreach (var (prop, v) in AutoMuteProps(s)) QueuePlayerProp(prop, v);
    }

    // `player.automute_active` — one quick `get`; a stalled or absent player: not auto-muted.
    public static bool AutoMuteActive()
    {
        var c = C;
        if (!c.SocketExists) return false;
        try { return c.Call("get", new Dictionary<string, object?> { ["path"] = "player.automute_active" }, LiascapePlayerClient.QuickMs).GetProperty("value").ValueKind == JsonValueKind.True; }
        catch (LiascapePlayerException) { return false; }
    }

    // The user unmutes an auto-mute (toggle-mute): audible now, and the player holds off until the foreign audio ended.
    public static void ReleaseAutoMute() => QueueEssential(() => { C.TryCall("automute.release", null, LiascapePlayerClient.QuickMs); });

    // the selftest's stand-in for the player: a queued player-level set hands it (prop, value) instead of sending it
    internal static Action<string, object>? TestPlayerProp;

    private static void QueuePlayerProp(string prop, object v) => QueuePlayerProp(prop, () => v);

    // `value` is read when the set runs
    private static void QueuePlayerProp(string prop, Func<object> value) =>
        QueueSet("player:" + prop, () => { var v = value(); if (TestPlayerProp is { } t) t(prop, v); else SetPlayerProp(C, prop, v); });

    private static void SetPlayerProp(LiascapePlayerClient client, string prop, object v)
    {
        if (!client.SocketExists) return; // a new player gets them at its first switch / reapply
        client.TryCall("set", new Dictionary<string, object?> { ["path"] = $"player.{prop}", ["value"] = v }, LiascapePlayerClient.QuickMs);
    }

    // ---- transition outcomes, by corr (events + a log-poll safety net) ------------------------
    private static readonly ConcurrentDictionary<string, TaskCompletionSource<string>> _waiters = new();
    private static readonly ConcurrentDictionary<string, (string outcome, long at)> _recent = new();
    private static volatile string? _lastCorr;
    // corr of the most recent switch this process requested (the handoff gate for the next aligned one)
    public static string? LastCorr => _lastCorr;
    // the same per target ("all" or a screen's id): a failure is told only for its own target's latest switch
    private static readonly ConcurrentDictionary<string, string> _lastCorrOf = new(StringComparer.Ordinal);

    internal static void OnEvent(string kind, JsonElement e)
    {
        if (kind.StartsWith("program.", StringComparison.Ordinal))
        {
            // the player's rotation: the mirror + what the UI is told — no source changed
            LiascapePlayerProgram.OnEvent(kind, e);
            return;
        }
        if (kind is "source.ready" or "vram.released" or "vram.resuming") NoteOpened(kind, e);
        if (kind is "source.ready" or "vram.resuming") return; // no source changed
        if (kind == "scene.loudness")
        {
            // a scene's loudness report (the first after ~60 s of audible play, then refined) — no source changed;
            // store + apply off this callback
            StoreLive(e, "OnSceneLoudness", () => { if (SceneLoudnessOf(e) is { } r) OnSceneLoudness(r.Path, r.Key, r.Lufs, r.Peak, r.Seconds, r.Complete, r.State); });
            return;
        }
        if (kind == "scene.fonts")
        {
            // a scene loaded: which of its fonts this machine shows with stand-ins — no source changed; stored off this callback
            var fp = Str(e, "path");
            var list = FontStandInsOf(e);
            if (fp.Length > 0 && list != null) _ = Task.Run(() =>
            {
                try { OnSceneFonts(fp, list); }
                catch (Exception ex) { LiascapePlayerClient.Log($"OnSceneFonts threw: {ex.Message}"); }
            });
            return;
        }
        if (kind is "vram.held" or "vram.waiting" or "vram.released" or "vram.switched" or "vram.switch_ended")
        {
            // the player's low-VRAM hold took the wallpapers or let go, or `switch` mode played a lighter item in its
            // place: the UI says why (VramHoldChanged → OnVramHold); no source changed which file it shows (a switch's
            // own `transition.*` says that)
            C.ApplyVramEvent(kind, e);
            return;
        }
        if (kind is "output.added" or "output.removed" or "output.changed")
        {
            // a monitor plugged in, unplugged or moved: its screen setup found or made, its group and use put back
            InvalidateSources();
            if (kind == "output.added") LiascapePlayerScreens.Came();
            _ = LiascapePlayerScreens.Sync();
            return;
        }
        if (kind == "sound.heard")
        {
            // "Sound from" picked another screen: the pages say which are heard
            LiascapePlayerScreens.Heard(e);
            _ = Task.Run(MeasureShown);
            return;
        }
        if (kind == "source.rejected")
        {
            // a value a source refused (it keeps playing; e.g. an `af` mpv couldn't build → it plays without it,
            // un-normalized) — no source changed, only worth a line in the log
            var rp = Str(e, "path");
            LiascapePlayerClient.Log($"player refused {Str(e, "prop")} on {Str(e, "id")} ({(rp.Length > 0 ? Path.GetFileName(rp) : "?")}): {Str(e, "reason")}");
            return;
        }
        // every subscribed kind (LiascapePlayerClient.Topics) may change which sources show which file
        InvalidateSources();
        if (kind == "source.broken")
        {
            // a scene's worker crashed past its restart budget: mark it crashed (skipped unless
            // whitelisted, D6), tell the UI, advance a rotation playing it — off this callback
            var broken = Str(e, "path");
            LiascapePlayerClient.Log($"scene {Path.GetFileName(broken)} is broken ({Str(e, "reason")}; record {Str(e, "record")})");
            StoreLive(e, "OnSceneBroken", () => { if (broken.Length > 0) PlayerHelper.OnSceneBroken(broken); });
            return;
        }
        if (kind == "scene.vram_exceeded")
        {
            // the VRAM guard stopped a scene's worker: like a broken scene for playback (a rotation
            // advances), but never marked crashed — the UI says why
            var stopped = Str(e, "path");
            double used = e.TryGetProperty("used_mib", out var u) && u.ValueKind == JsonValueKind.Number ? u.GetDouble() : 0;
            double limit = e.TryGetProperty("limit_mib", out var l) && l.ValueKind == JsonValueKind.Number ? l.GetDouble() : 0;
            LiascapePlayerClient.Log($"scene {Path.GetFileName(stopped)} stopped by the VRAM guard ({used:0} MiB > {limit:0} MiB)");
            StoreLive(e, "OnSceneVramStopped", () => { if (stopped.Length > 0) PlayerHelper.OnSceneVramStopped(stopped, used, limit); });
            return;
        }
        if (kind is "scene.renderer_missing" or "scene.renderer_found")
        {
            // a worker couldn't load the scene renderer (LWE's core gone: no scene plays, none of them is to blame, nothing
            // is marked crashed; a switch to it fails on its own, `transition.failed`), or one loads it again: the
            // player's `hello` now says so → RendererMissing (OnRendererMissing). Guard: adapter IT § "a scene worker
            // that can't load the scene renderer"
            LogRendererFact(kind, e, live: true);
            StoreLive(e, "OnRendererFact", C.RefreshHello);
            return;
        }
        TrackIntent(kind, e);
        var outcome = OutcomeOf(kind, e);
        if ((outcome == null && kind != "transition.started") || !e.TryGetProperty("corr", out var c) || c.ValueKind != JsonValueKind.String) return;
        var corr = c.GetString()!;
        if (outcome == null)
        {
            Started(corr, cut: Str(e, "effect_id").Length == 0);
            // `cur:*` (/current) names B from here, and only from here. /apply announced B when it was requested, so a page
            // that loaded in between missed that and read /current while it still said A (or nothing): tell every client
            // again now. B's path comes with the event (no query to time out into a "nothing plays"); Broadcast never
            // blocks, so it goes from this thread, in the events' order. Guard: matrix load:afterApply:wsEarly
            // On the target the switch was for (its `transition.scheduled`'s outputs): a screen's own wallpaper is never
            // announced as All's.
            if (e.TryGetProperty("b", out var b) && Str(b, "path") is { Length: > 0 } bPath)
            {
                var target = TargetOfCorr(corr);
                if (target == "all") _lastCur = bPath;
                if (Str(e, "effect_id").Length == 0) _cutting[target] = (corr, bPath, Environment.TickCount64);
                else _cutting.TryRemove(target, out _); // `cur:` names an effect's B from its start
                RecentWallpapers.NoteSoon(bPath);
                PlayerHelper.AnnounceWallpaper(bPath, target);
                _ = Task.Run(MeasureShown);
            }
            return;
        }
        foreach (var c0 in _cutting) if (c0.Value.Corr == corr) _cutting.TryRemove(c0);
        Interlocked.Increment(ref _eventOutcomes);
        Record(corr, outcome);
        // our latest switch FAILED (a file mpv can't play): A stays on screen, but every client was told B when it was
        // requested (wallpaper-changed) — the UI marked a wallpaper playing that never showed (matrix apply:broken).
        // Tell them what's really there; off this callback, which must never block on a request.
        if (kind == "transition.failed" && TargetOfCorr(corr) is var failedOn && _lastCorrOf.TryGetValue(failedOn, out var latest) && latest == corr)
        {
            _ = Task.Run(() => PlayerHelper.AnnounceWallpaper(CurrentPathOrLast(failedOn), failedOn));
        }
    }

    // A live outbox fact: stored off the event thread, its `outbox_seq` acked only once that returned.
    private static void StoreLive(JsonElement e, string what, Action store) =>
        _ = Task.Run(() =>
        {
            try { store(); C.OutboxHandled(e); }
            catch (Exception ex) { LiascapePlayerClient.Log($"{what} threw: {ex.Message}"); }
        });

    // a `scene.fonts` event's `stand_ins` ([{font, shown}], every entry with both names); null = not a usable event
    public static List<FontStandIn>? FontStandInsOf(JsonElement e)
    {
        if (!e.TryGetProperty("stand_ins", out var a) || a.ValueKind != JsonValueKind.Array) return null;
        var list = new List<FontStandIn>();
        foreach (var x in a.EnumerateArray())
            if (x.ValueKind == JsonValueKind.Object && Str(x, "font") is { Length: > 0 } f && Str(x, "shown") is { Length: > 0 } sh)
                list.Add(new FontStandIn { Font = f, Shown = sh });
        return list;
    }

    // `scene.fonts`: keep the stand-ins with the item (the item sidebar's "Uses Consolas, shown with Cascadia Mono" line) and
    // tell the pages when they changed; a path the library doesn't hold changes nothing. Guard: player-selftest
    // "scene.fonts reaches the backend", probe-sidebar lib:fontStandIn
    private static void OnSceneFonts(string path, List<FontStandIn> list)
    {
        _lastSceneFonts = (path, list);
        if (!LibraryService.StoreFontStandIns(path, list)) return;
        LiascapePlayerClient.Log($"scene {Path.GetFileName(path)} fonts: "
            + (list.Count == 0 ? "every one installed" : string.Join(", ", list.Select(s => $"{s.Font} shown with {s.Shown}"))));
        Liascape.Web.EventBus.ItemChanged(path, (nameof(LibraryItem.FontStandIns), list.Count == 0 ? null : list));
    }

    private static (string Path, List<FontStandIn> List)? _lastSceneFonts;
    // the last `scene.fonts` report handled (self-test evidence)
    public static (string Path, List<FontStandIn> List)? LastSceneFonts => _lastSceneFonts;

    // a `scene.loudness` report's fields (live or from the outbox); null = not a usable one
    private sealed record LoudnessReport(string Path, string Key, double Lufs, double? Peak, double Seconds, bool Complete, JsonElement? State);
    private static LoudnessReport? SceneLoudnessOf(JsonElement e)
    {
        var lp = Str(e, "path");
        double? Num(string k) => e.TryGetProperty(k, out var v) && v.ValueKind == JsonValueKind.Number ? v.GetDouble() : null;
        if (lp.Length == 0 || Num("lufs") is not double lufs || Num("seconds") is not double secs) return null;
        bool complete = e.TryGetProperty("complete", out var cv) && cv.ValueKind == JsonValueKind.True;
        JsonElement? state = e.TryGetProperty("state", out var sv) && sv.ValueKind == JsonValueKind.Object ? sv.Clone() : null;
        // `key`: the source's `loudness_key` (its audio configuration; "" = none)
        return new LoudnessReport(lp, Str(e, "key"), lufs, Num("peak_dbfs"), secs, complete, state);
    }

    // An entry of the player's outbox — a fact it recorded while no backend listened (or one this backend
    // also saw live: every handler here is idempotent), drained on (re)subscribing, on the drain's thread. It is acked
    // once this returns, so it stores synchronously. The player already did what playback needed (a rotation advanced);
    // only what the library keeps is done here: `source.broken` → marked crashed (+ the UI told, the program's item
    // skipped) unless it already is; `scene.loudness` → the index (MergeSceneLoudness keeps the longest measurement) and
    // the live normalization; `scene.vram_exceeded` → logged only (UI text of a moment that has passed). Throws when a
    // fact couldn't be saved. While one stays unacked, those after it come again with every drain, an app start later too:
    // a break of a scene the library no longer has, already marked, or from before the user's Clear or the item itself (`at` =
    // when the player recorded it) does nothing again. Guard: player-selftest OutboxDrainAssertions
    private static void OnOutboxEvent(string kind, JsonElement f, DateTimeOffset? at)
    {
        var path = Str(f, "path");
        switch (kind)
        {
            case "source.broken":
                PlayerHelper.OnSceneBroken(path, at ?? DateTimeOffset.UtcNow);
                return;
            case "scene.loudness":
                if (SceneLoudnessOf(f) is { } r) OnSceneLoudness(r.Path, r.Key, r.Lufs, r.Peak, r.Seconds, r.Complete, r.State);
                return;
            case "scene.vram_exceeded":
                double Num(string k) => f.TryGetProperty(k, out var v) && v.ValueKind == JsonValueKind.Number ? v.GetDouble() : 0;
                LiascapePlayerClient.Log($"scene {Path.GetFileName(path)} was stopped by the VRAM guard while the backend was away ({Num("used_mib"):0} MiB > {Num("limit_mib"):0} MiB)");
                return;
            case "scene.renderer_missing" or "scene.renderer_found":
                // a fact of the past (maybe of an earlier player process): what holds now is the running player's word
                LogRendererFact(kind, f, live: false);
                C.RefreshHello();
                return;
        }
    }

    private static void LogRendererFact(string kind, JsonElement f, bool live)
    {
        var away = live ? "" : " while the backend was away";
        var p = Str(f, "path");
        LiascapePlayerClient.Log(kind == "scene.renderer_found"
            ? $"a scene worker loads the scene renderer again ({Str(f, "via")}){away}"
            : $"{(p.Length > 0 ? $"scene {Path.GetFileName(p)}" : "a scene")} couldn't play{away}: {Str(f, "reason")} ({Str(f, "detail")})");
    }

    // The latch moved (LiascapePlayerClient.RendererMissing: the player's hello, or scene-check with no player): every scene
    // greys or comes back at once (WS `scenes-blocked {reason}`; `/current` carries it for a page that loads later), and
    // the program's items take the scene capability's skip with it (ScenesPlayable follows the capability). Never a crash mark.
    private static void OnRendererMissing(string? reason) => _ = Task.Run(() =>
    {
        try
        {
            LiascapePlayerClient.Log(reason == null ? "scenes can play again: a worker loads the scene renderer" : $"scenes can't play: {reason}");
            PlayerHelper.OnScenesBlocked(reason);
        }
        catch (Exception ex) { LiascapePlayerClient.Log($"OnRendererMissing threw: {ex.Message}"); }
    });

    // The low-VRAM hold took the wallpapers or let go (LiascapePlayerClient.VramHold): WS `vram-hold {message}`, and
    // `/current.vramHold` for a page that loads later, so a held screen is never a silent black or frozen one.
    // One at a time, each publishing the hold as it stands when it runs (not the change that queued it): pool tasks finish
    // in any order, and a "held" published after the "released" would leave the notice up with nothing held.
    private static readonly object _vramHoldPub = new();
    private static (bool Any, VramHoldInfo? Hold) _vramHoldSaid;
    private static void OnVramHold(VramHoldInfo? changed) => _ = Task.Run(() =>
    {
        lock (_vramHoldPub)
        {
            try
            {
                var hold = C.VramHold;
                if (_vramHoldSaid.Any && Equals(_vramHoldSaid.Hold, hold)) return; // a later change's task said it already
                _vramHoldSaid = (true, hold);
                LiascapePlayerClient.Log(hold == null ? "the low-VRAM hold let go" : $"held for low video memory: {PlayerHelper.VramHoldMessage(hold)}");
                PlayerHelper.OnVramHold(hold);
            }
            catch (Exception ex) { LiascapePlayerClient.Log($"OnVramHold threw: {ex.Message}"); }
        }
    });

    // `scene.loudness`: store it under its configuration (`key`; the measurement covering the most audible play wins —
    // MergeSceneLoudness) — the value the scene's NEXT play starts with. A play in progress keeps its normalization
    // (docs/decisions.md § "Set scene normalization once per play"), except once: the
    // report that completes the configuration's first window (`WindowReached`) sets the live sources' `gain.normalize`
    // (LandSceneNormalize — a 500 ms ramp, the same worker keeps playing).
    private static void OnSceneLoudness(string path, string key, double lufs, double? peak, double seconds, bool complete, JsonElement? state)
    {
        var r = LibraryService.StoreSceneLoudness(path, key, lufs, peak, seconds, complete, state);
        if (r.Lost) throw new IOException($"the loudness of {Path.GetFileName(path)} isn't saved"); // its outbox entry stays, as a crash mark's does
        var inv = System.Globalization.CultureInfo.InvariantCulture;
        LiascapePlayerClient.Log($"scene {Path.GetFileName(path)} loudness {lufs.ToString("0.0", inv)} LUFS over {seconds.ToString("0.0", inv)} s"
            + (key.Length > 0 ? $" [{key}]" : "") + (complete ? "" : " (partial)")
            + (!r.Stored ? " — kept the stored one"
                : r.WindowReached ? (r.Applied ? " — stored, applied" : " — stored (< 0.5 LU: not applied)") + " — its window is measured: this play's normalization is set now, once"
                : r.Applied ? " — stored, applied from its next play (this play keeps its normalization)"
                : " — stored (< 0.5 LU: not applied)"));
        if (r.Stored) Liascape.Web.SceneLoudnessOps.BroadcastItem(path);
        if (r.Stored) LiascapePlayerProgram.PushItem(path); // its next source starts at this value and continues this measurement (`loudness_seed`)
        if (r.WindowReached && SettingsService.Load().NormalizeAudio) LandSceneNormalize(path, key);
    }

    private static int _eventOutcomes;
    // terminal outcomes that arrived as subscribed events (vs the log poll) — self-test evidence
    public static int EventOutcomes => Volatile.Read(ref _eventOutcomes);

    // The player restarted: its corr counter starts over, so every recorded outcome and pending wait
    // belongs to the dead process → forget them (the waits end as failed → the caller's fallback).
    // The new process's graph starts from its own snapshot (which may be stale — a save that
    // hadn't caught up before the crash — or, from the 4th restart in a 60 s window, not restored at
    // all, docs/player/modules/persistence.md § Supervisor) — never from what the backend's MODEL says should be
    // showing. Re-apply every current effective setting through the ordered queue so neither gap can
    // leave a stale value on screen. Fire-and-forget: this runs ON the client's event-reading callback
    // (inside LiascapePlayerClient.Call's lock for the request-connection case), so it must never block —
    // Queue(...) returns at once; ReapplyAllNow runs later, on the thread pool.
    // The wallpaper too (`ReconcileShown`): queued FIRST — before the pending waits fail, so a switch their
    // callers request again ("failed:player restarted") comes after it.
    private static void OnRestarted()
    {
        LiascapePlayerClient.Log("liascape-player restarted (new pid) — pending switch waits end as failed");
        InvalidateSources();
        _recent.Clear();
        _startedAt.Clear();
        _onStarted.Clear();
        _cutting.Clear();
        _lastCorr = null;
        _lastCorrOf.Clear();
        if (_intent is { } it) _intent = it with { Corr = null }; // corr ids start over in the new process
        foreach (var (id, oi) in _ownIntent) _ownIntent[id] = oi with { Corr = null };
        _corrTarget.Clear();
        ForgetOpenedAll(); // source ids too: a new one is no source of the old player's with its file open
        _layoutOf.Clear(); // the sync the reapply makes finds what its snapshot has
        QueueEssential(LiascapePlayerProgram.RetryLostDestroy); // first: it would play over the wallpaper put back
        QueueEssential(LiascapePlayerProgram.EndReplaced); // and one the player ended, back from an older snapshot
        QueueEssential(ReconcileShown);
        QueueEssential(AnnounceShownAfterRestart);
        foreach (var (k, w) in _waiters) { _waiters.TryRemove(k, out _); w.TrySetResult("failed:player restarted"); }
        ReapplyAll();
        LiascapePlayerProgram.OnRestarted();
    }

    // ---- what the screen should show: the backend's model of it (the reapply for the wallpaper) ----------
    // A restarted player shows what its snapshot holds, and that can be behind the backend: every write is
    // fsync'ed (2.4 s measured under I/O load), so a crash right after a switch brings back the wallpaper
    // BEFORE it — and the settings reapply alone would leave it on screen while the backend and every UI
    // say otherwise. The player can't close that window itself (a switch's reply can't wait for an
    // fsync), so the backend, the one authority on WHAT plays, puts it back.
    // `_intent` = what this backend last put on screen: its switch's B from its request (it shows within ms, or its
    // switch fails), nothing after our `stop`. Unknown (null) when another client switched (a `transition.scheduled` for a path we didn't
    // request — a second backend, `ctl`), our switch failed, or before our first switch: then the
    // player's own state stands.
    private sealed record Intent(string? Path, string? Corr);
    private static volatile Intent? _intent;
    // the same for each screen with its own wallpaper (its id → what this backend last put on it); All's is `_intent`
    private static readonly ConcurrentDictionary<string, Intent> _ownIntent = new(StringComparer.Ordinal);
    // the target of each switch the player scheduled (from `transition.scheduled`'s outputs): its start announces there
    private static readonly ConcurrentDictionary<string, string> _corrTarget = new(StringComparer.Ordinal);

    private static void SetIntent(string target, Intent? it)
    {
        if (target == "all") { _intent = it; return; }
        if (it == null) _ownIntent.TryRemove(target, out _); else _ownIntent[target] = it;
    }

    private static Intent? IntentOf(string target) => target == "all" ? _intent : _ownIntent.TryGetValue(target, out var it) ? it : null;

    // A screen back on All (or every screen, `id` null): nothing of its own to put back after a restart or a replug.
    internal static void ForgetScreenIntent(string? id)
    {
        if (id == null) _ownIntent.Clear(); else _ownIntent.TryRemove(id, out _);
    }
    private static volatile string? _requesting; // the path of the `transition` request in flight (its events can beat the reply)

    // a failed / cancelled switch of ours is Record's (ClearIntentOf): it runs for the events and the log poll alike
    private static void TrackIntent(string kind, JsonElement e)
    {
        if (kind != "transition.scheduled") return;
        var outputs = e.TryGetProperty("outputs", out var o) && o.ValueKind == JsonValueKind.Array
            ? o.EnumerateArray().Select(x => x.GetString() ?? "").ToList() : [];
        var target = LiascapePlayerScreens.TargetOf(outputs);
        if (Str(e, "corr") is { Length: > 0 } corr)
        {
            _corrTarget[corr] = target;
            if (_corrTarget.Count > 256) foreach (var k in _corrTarget.Keys.Take(64)) _corrTarget.TryRemove(k, out _);
        }
        var path = Str(e, "path");
        if (path.Length > 0 && path != _requesting && path != IntentOf(target)?.Path)
            SetIntent(target, null); // another client's switch (a program's too): what shows there is theirs
    }

    // ours didn't show (failed / taken over): the player's state stands
    private static void ClearIntentOf(string corr)
    {
        if (_intent?.Corr == corr) _intent = null;
        foreach (var (id, it) in _ownIntent) if (it.Corr == corr) _ownIntent.TryRemove(id, out _);
    }

    // the target a switch of `corr` was for ("all" when it isn't known)
    private static string TargetOfCorr(string corr) => _corrTarget.TryGetValue(corr, out var t) ? t : "all";

    // Queued by OnRestarted, so ordered with every switch and stop: the screen shows `_intent` again. A
    // live transition to it (requested since the restart), or it shown on any layer / parked → nothing.
    // Else a cut to it (or a stop, after our own stop). Any transition settings would do — what matters
    // is that the screen and the backend agree again.
    private static void ReconcileShown() => ReconcileShown("restarted");

    private static void ReconcileShown(string why)
    {
        var client = C;
        if (!client.SocketExists) return;
        ReconcileAll(client, why);
        foreach (var (id, it) in _ownIntent) ReconcileOwn(client, id, it, null, why);
    }

    // A screen with its own wallpaper shows `it` (else, with no intent known here — a backend started since — what its
    // setup's session names, when it shows nothing at all); one not connected waits for its replug.
    private static void ReconcileOwn(LiascapePlayerClient client, string id, Intent? it, string? session, string why)
    {
        var conns = LiascapePlayerScreens.ConnectorsOf(id);
        // after this backend's stop (`it` with no path) nothing goes back on it, its saved session neither: a stop that
        // didn't reach the player is ReconcileAll's, for every output
        if (conns.Count == 0 || (it != null ? it.Path : session) is not { } path) return;
        if (PlayerProgram.For(id).Owns) return; // its own rotation owns what shows there (the player restores it)
        var shown = ShownOrIncoming(client, parked: false, conns);
        if (shown == null || shown.Contains(path) || (it == null && shown.Count > 0)) return;
        if (it == null && (Stopped(client) || !Playable(path, id, why))) return;
        LiascapePlayerClient.Log($"liascape-player {why}: screen {id} shows {(shown.Count > 0 ? string.Join(", ", shown.Select(Path.GetFileName)) : "nothing")}"
            + $" — its own wallpaper is {Path.GetFileName(path)}: switching to it (cut)");
        Interlocked.Increment(ref _reconciles);
        Switch(path, SettingsService.Load(), null, id);
    }

    // After a screen sync: an output whose group has no peer and no program keeps the picture it had (a replug, a group
    // change), so each target with a wallpaper of ours is put back on its own outputs. Only while some screen has its
    // own wallpaper (`anyOwn`, connected or not: one unplugged last leaves its picture parked, and the player shows that on
    // whatever comes back first): with every screen on All the player's own hotplug rules show the right one.
    // Guards: adapter IT § "screens: apply on a screen" ("VIRTUAL-2 replugged"), § "screens: what plays across replugs,
    // restarts and screens out of use"
    internal static void ReconcileScreens(LiascapePlayerClient client, bool anyOwn, IReadOnlyDictionary<string, string?> sessions)
    {
        if (!anyOwn || LiascapePlayerScreens.Connected.Count == 0) return; // no monitor: what is parked stays, a replug decides
        var own = LiascapePlayerScreens.OwnTargets();
        ReconcileAll(client, "regrouped");
        foreach (var id in own) ReconcileOwn(client, id, IntentOf(id), sessions.TryGetValue(id, out var sp) ? sp : null, "regrouped");
    }

    // After a screen went back on All (`/screens/{id} {follow: true}`) with no screen of its own left, which ReconcileScreens
    // leaves alone: when nothing else followed All (the others own or unplugged), no output shows All's wallpaper to join.
    // Not part of the sync: an apply on All regroups too, and plays its own next. Guard: adapter IT § "screens: apply on a
    // screen" ("alone and back on All"), probe-screens screens:car:singleOwn
    internal static Task ShowAllAgain() => QueueSet("screens:all", () => { if (LiascapePlayerScreens.OwnTargets().Count == 0) ReconcileAll(C, "regrouped"); });

    private static void ReconcileAll(LiascapePlayerClient client, string why)
    {
        var intent = _intent;
        // no switch of this backend's yet (the app restarted since): after a regroup, what All plays is the saved session's
        // wallpaper; a restarted player shows its own snapshot
        var saved = intent == null && why == "regrouped" && SettingsService.Load().LastSession is { Playlist: false, Paths: [var last, ..] } ? last : null;
        if (intent == null && saved == null) return;
        // a rotation: the player owns what shows (its program restored with the snapshot, the reapply re-loads one it lost —
        // LiascapePlayerProgram.Reapply); a backend switch from before the program must not be put back
        if (LiascapePlayerProgram.Owns) return;
        if ((saved ?? intent?.Path) is not { } path) { ReconcileStop(client, why); return; }
        IReadOnlyList<string>? conns = null;
        if (LiascapePlayerScreens.OwnTargets().Count > 0)
        {
            conns = LiascapePlayerScreens.ConnectorsOf("all");
            if (conns.Count == 0) return; // no screen follows All: nothing shows All's wallpaper until one does
        }
        var shown = ShownOrIncoming(client, parked: true, conns);
        if (shown == null) return; // no answer: the reapply logs it; the next switch catches up anyway
        if (shown.Contains(path) || (saved != null && (Stopped(client) || !Playable(path, "all", why)))) return;
        LiascapePlayerClient.Log($"liascape-player {why} showing {(shown.Count > 0 ? string.Join(", ", shown.Select(Path.GetFileName)) : "nothing")}"
            + (why == "restarted" ? " (its snapshot was behind)" : "")
            + $" — {(saved != null ? "the last session is" : "the backend last switched to")} {Path.GetFileName(path)}: switching {(why == "restarted" ? "back" : "to it")} (cut)");
        Interlocked.Increment(ref _reconciles);
        Switch(path, SettingsService.Load(), null);
    }

    // Nothing on any output, nor parked: stopped (or never started), so no saved wallpaper comes back by itself. No answer
    // counts too: nothing is put over what can't be asked. Guard: adapter IT § "screens: what plays across replugs, restarts
    // and screens out of use" ("stopped, then the app restarted")
    private static bool Stopped(LiascapePlayerClient client) => ShownOrIncoming(client, parked: true) is not { Count: > 0 };

    // The gates of an apply for a saved wallpaper (no switch of this backend's): one that can't play now (a scene with scenes
    // off, a file gone) is left to the restore, which says so (PlayerHelper.RestoreAll, RestoreScreens)
    private static bool Playable(string path, string target, string why, IReadOnlyCollection<string>? connected = null)
    {
        try
        {
            PlayerHelper.CheckApplicable(path);
            if (ScreenRules.SceneRefusal(target, PlayerHelper.IsScenePath(path), ScreensService.Load(), connected ?? LiascapePlayerScreens.ConnectedIds) is string no)
                throw new InvalidOperationException(no);
            return true;
        }
        catch (InvalidOperationException e)
        {
            LiascapePlayerClient.Log($"liascape-player {why}: {(target == "all" ? "All's" : $"screen {target}'s own")} wallpaper {Path.GetFileName(path)} can't play ({e.Message}) — not switching to it");
            return false;
        }
    }

    // The same for a pick that ends a playlist (LiascapePlayerProgram.EndReplaced), whose file must be there too: an
    // unmounted folder is no reason to end what plays. Asked before the first screen sync: any screen may be connected
    internal static bool CanPutBack(string path, string target) =>
        (File.Exists(path) || Directory.Exists(path))
        && Playable(path, target, "met with a playlist replaced since", ScreensService.Load().Screens.Select(s => s.Id).ToList());

    // `picks` (target → path): wallpapers that reached no player, now what this backend last put on screen there: each goes on
    // its target's outputs unless it is there (a screen not connected: at its replug), playing, as its Apply would have left
    // it. A page may have read that the playlist plays: with no switch to tell it, it is told here. A stall in here swallows
    // the unpause or the reads before a switch: counted as a lost switch, so the answer after it puts the pick on, playing.
    internal static void PutBack(LiascapePlayerClient client, IReadOnlyDictionary<string, string> picks)
    {
        foreach (var (target, path) in picks) if (IntentOf(target) == null) SetIntent(target, new Intent(path, null));
        if (picks.Count > 0) UnpausePick(client);
        LiascapePlayerScreens.SyncNow(client); // each target's outputs, before a switch names them
        ReconcileShown("met with a playlist replaced since");
        foreach (var target in picks.Keys)
            if (IntentOf(target)?.Corr == null) PlayerHelper.AnnounceWallpaper(CurrentPathOrLast(target), target);
        if (picks.Count > 0 && client.IsStalled) LostToStall("the wallpaper picked in a playlist's place");
    }

    private static volatile bool _unpauseLost; // PutBack's, in a stall
    private static void UnpausePick(LiascapePlayerClient client) =>
        _unpauseLost = client.TryCall("set", new Dictionary<string, object?> { ["path"] = "player.paused", ["value"] = false }, LiascapePlayerClient.QuickMs) == null && client.IsStalled;

    // `restore`: this process's last wallpaper for `target` went out in no switch (a pick PutBack couldn't put on), and
    // something else is there
    internal static bool NotPutOn(string target) =>
        IntentOf(target) is { Path: { } path, Corr: null } && ShownOn(target) is { Count: > 0 } shown && !shown.Contains(path);

    // This backend's last word on All was a stop, and the player still shows something: the stop is global (the player's
    // `stop` takes no outputs), so it's checked on every output this backend stopped — All's, and each screen of its own
    // the stop reached (an own screen with no path) — not only All's: with every screen on its own wallpaper All has none.
    // Nothing when a wallpaper or a rotation of this backend's went on a screen since: the stop would end it too.
    // Guard: self-test StopScopeAssertions
    private static void ReconcileStop(LiascapePlayerClient client, string why)
    {
        var (check, conns) = StopScope(_ownIntent.Values.Any(o => o.Path != null) || PlayerProgram.Known.Any(p => p.Owns),
            LiascapePlayerScreens.OwnTargets().Count, LiascapePlayerScreens.ConnectorsOf("all"),
            _ownIntent.Keys.Select(LiascapePlayerScreens.ConnectorsOf));
        if (!check) return;
        var shown = ShownOrIncoming(client, parked: true, conns);
        if (shown == null || shown.Count == 0) return;
        LiascapePlayerClient.Log($"liascape-player {why} showing {string.Join(", ", shown.Select(Path.GetFileName))} after the backend stopped — stopping it");
        Stop();
    }

    // Where a lost stop is checked: nowhere once a wallpaper or a rotation of ours went on since (`liveSince`); every output
    // (null) while no screen has its own wallpaper; else All's outputs and each stopped own screen's. Guard: self-test
    // StopScopeAssertions
    internal static (bool Check, IReadOnlyList<string>? Conns) StopScope(bool liveSince, int ownTargets, IReadOnlyList<string> allConns,
        IEnumerable<IReadOnlyList<string>> stoppedOwn) =>
        liveSince ? (false, null)
        : ownTargets == 0 ? (true, null)
        : (true, allConns.Concat(stoppedOwn.SelectMany(c => c)).Distinct().ToList());

    // Queued by OnRestarted right after ReconcileShown: tell every client what the restarted player shows. A page loaded
    // in the restart's gap read /current while no player answered ("nothing plays" — honest then: what comes back is the
    // player's snapshot, which may be behind or, past the restart budget, not restored at all), and the new process
    // resumes its item without a `transition.started`, so nothing else would correct that page. Skipped when a switch of
    // ours was requested since the restart (the reconcile's own cut, or a click): its start or failure announces it, and
    // /current may still name A here. Guard: matrix load:duringRestart
    // Skipped too when a Play's program switch went out on this player (the restart was that Play's own start): its start
    // announces B, and this answer, A or nothing, would end the pressed Play's "Starting" before B shows. Guard:
    // probe-plbar bar:playCold
    private static void AnnounceShownAfterRestart()
    {
        if (PlayerHelper.OnWallpaperChanged == null) return;
        if (_intent?.Corr == null && !LiascapePlayerProgram.SwitchedOn(C.Generation)) PlayerHelper.AnnounceWallpaper(CurrentPathOrLast());
        foreach (var id in LiascapePlayerScreens.OwnTargets())
            if (IntentOf(id)?.Corr == null) PlayerHelper.AnnounceWallpaper(CurrentPath(id), id);
    }

    private static int _reconciles;
    // how many times a restart's screen was put back to the backend's last switch — self-test/IT evidence
    public static int Reconciles => Volatile.Read(ref _reconciles);

    // The reapply, the other half: a mutation made while the stall breaker was open is dropped, not queued
    // (LiascapePlayerClient.QuickMs + the breaker — see the "Threading" section of player-adapter.md) and
    // never replayed on its own. The breaker closing (the player answered again) is exactly the moment
    // to catch up — same fire-and-forget Queue, same reasoning as OnRestarted above.
    private static void OnRecovered()
    {
        LiascapePlayerClient.Log("liascape-player answered again after a stall — re-applying settings (R81)");
        if (_lostToStall) QueueEssential(ReconcileAfterStall); // first: a lost click is what the user waits for
        ReapplyAll();
        QueueEssential(() => LiascapePlayerProgram.SendMoves(C)); // a rename the stall swallowed
        LiascapePlayerProgram.Reapply();
    }

    // ---- a switch / stop the stall swallowed -------------------------------------------------------------
    // The queue's worker meets a stalled player (SIGSTOPped, a 13–34 s loop stall seen in the field, a machine at
    // load 90): `Ready` finds no answer (hello 1 s + the supervisor wait 2 s, the breaker opens) or the `transition`
    // request times out — dropped silently, the switch would be lost for good: the settings reapply above doesn't
    // carry it, so the screen would keep the old wallpaper while the UI names the new one (Guard: the adapter IT's
    // "two clicks on a stalled player"). So such a switch is the backend's intent all the
    // same (`_intent`, what a restart puts back too) and `_lostToStall` is set; a probe pings the player until it
    // answers (nothing else may call it for minutes: the UI closed, no rotation), and the breaker closing queues
    // `ReconcileAfterStall` — `ReconcileShown`'s check: the intent shown or incoming (the timed-out request may have
    // reached the player after all) → nothing; else a switch to it (a stop after our stop). A newer click while
    // still stalled only moves `_intent`: the newest one shows, once.
    private static volatile bool _lostToStall;
    private static int _probing; // 1 = ProbeUntilAnswered runs
    private const int LostProbeEveryMs = 500;
    private static readonly TimeSpan LostProbeFor = TimeSpan.FromMinutes(30);

    private static int _lostSwitches;
    // switches / stops a stall swallowed (put back once the player answers) — self-test/IT evidence
    public static int LostSwitches => Volatile.Read(ref _lostSwitches);

    internal static void LostToStall(string what)
    {
        Interlocked.Increment(ref _lostSwitches);
        _lostToStall = true;
        LiascapePlayerClient.Log($"{what}: liascape-player is not responding — it runs once the player answers again");
        if (Interlocked.Exchange(ref _probing, 1) == 0) _ = Task.Run(ProbeUntilAnswered);
    }

    private static async Task ProbeUntilAnswered()
    {
        try
        {
            var sw = Stopwatch.StartNew();
            while (_lostToStall && sw.Elapsed < LostProbeFor)
            {
                await Task.Delay(LostProbeEveryMs).ConfigureAwait(false);
                var client = C;
                if (!_lostToStall || !client.SocketExists) continue; // gone: the next switch starts one (EnsureRunning)
                // an answer closes the breaker → Recovered → OnRecovered (a new pid → Restarted → OnRestarted: the same
                // reconcile); while it is open this fails fast without reaching the player. Answered with the breaker
                // already closed (another call closed it first, or a restart reconciled) → queued here; one runs, the
                // rest find the flag cleared.
                try { client.Call("hello", null, LiascapePlayerClient.QuickMs); }
                catch (LiascapePlayerException) { continue; }
                if (_lostToStall) _ = QueueEssential(ReconcileAfterStall);
                break;
            }
            if (_lostToStall) LiascapePlayerClient.Log($"liascape-player still not answering after {LostProbeFor.TotalMinutes:0} min — the next switch tries again");
        }
        finally { Interlocked.Exchange(ref _probing, 0); }
        if (_lostToStall && Interlocked.Exchange(ref _probing, 1) == 0) _ = Task.Run(ProbeUntilAnswered); // lost again meanwhile
    }

    private static void ReconcileAfterStall()
    {
        if (!_lostToStall) return;
        _lostToStall = false; // a switch below that is lost again sets it again
        LiascapePlayerProgram.RetryLostDestroy(); // a single wallpaper replaced a rotation in the stall: end it first
        if (_unpauseLost) UnpausePick(C);
        ReconcileShown("answered again after a stall");
        if (C.IsStalled) LostToStall("what a stall swallowed"); // again, maybe at a read before the switch
    }

    private static int _reapplyCount;
    // how many times ReapplyAllNow has actually run — self-test/IT evidence that the reapply fired.
    public static int ReapplyCount => Volatile.Read(ref _reapplyCount);

    // Put every current effective setting back onto the live graph — the resolver's full pass
    // (every live source its own value of every setting, the layer fit; diffed against a fresh `state`)
    // — through the SAME ordered queue as every other mutation (so this can never race or reorder
    // against a concurrent switch/set). Not the player-level pause (I3, below).
    // Coalescible: it reads every value when it runs, so one pending reapply covers any number.
    public static void ReapplyAll() => QueueSet("reapply", ReapplyAllNow);

    private static void ReapplyAllNow()
    {
        var client = C;
        if (!client.SocketExists) return;
        Interlocked.Increment(ref _reapplyCount);
        ResolveNow(new Req { Fresh = true });
        AssertPlayerProps(client, SettingsService.Load());
        LiascapePlayerScreens.SyncNow(client);
        var cur = CurrentPath();
        // I3 (final review): pause is NOT re-asserted. Its one authority is the player itself
        // (`player.paused`, persisted in its snapshot and restored with it): a keybind toggle runs
        // in a separate one-shot CLI process, and a restarted backend has no memory of it, so any
        // copy kept here goes stale and flipped the pause on its own after a crash/stall.
        bool? paused = null;
        try { paused = client.Call("get", new Dictionary<string, object?> { ["path"] = "player.paused" }, LiascapePlayerClient.QuickMs).GetProperty("value").ValueKind == JsonValueKind.True; }
        catch (LiascapePlayerException) { }
        LiascapePlayerClient.Log("liascape-player: re-applied effective settings" + (cur != null ? $" for {Path.GetFileName(cur)}" : " (nothing playing)")
            + $" (player.paused = {(paused is bool b ? b.ToString().ToLowerInvariant() : "?")}, kept)");
    }

    private static void Record(string corr, string outcome)
    {
        long now = Environment.TickCount64;
        _recent[corr] = (outcome, now);
        LayoutOver(corr);
        if (outcome != "handoff") ClearIntentOf(corr); // a failed / cancelled switch of ours (Requested checks the other order)
        if (_recent.Count > 256)
            foreach (var (k, v) in _recent) if (now - v.at > 120_000) _recent.TryRemove(k, out _);
        if (_waiters.Count > 256) // abandoned (timed-out) waits on corrs that never ended
            foreach (var (k, w) in _waiters) if (w.Task.IsCompleted) _waiters.TryRemove(k, out _);
        if (_waiters.TryRemove(corr, out var tcs)) tcs.TrySetResult(outcome);
    }

    // `transition.started` = Running: the effect animates and `cur:*` already names B — from here a new
    // request COMMITS it (→ handoff) and a cancel snaps back to A. An aligned switch is the session's
    // current item from here, not only from its handoff. The event can beat
    // the request's reply (different connections), so it's remembered by corr.
    private static readonly ConcurrentDictionary<string, (long At, bool Cut)> _startedAt = new();
    private static readonly ConcurrentDictionary<string, Action> _onStarted = new();

    private static void Started(string corr, bool cut)
    {
        long now = Environment.TickCount64;
        _startedAt[corr] = (now, cut);
        if (!cut) LayoutOver(corr);
        if (_startedAt.Count > 256)
            foreach (var (k, v) in _startedAt) if (now - v.At > 120_000) _startedAt.TryRemove(k, out _);
        if (_onStarted.TryRemove(corr, out var cb)) _ = Task.Run(cb); // off the event thread: it takes PlayerHelper's _lock
    }

    private static void WhenStarted(string corr, Action cb)
    {
        _onStarted[corr] = cb;
        if (_startedAt.ContainsKey(corr) && _onStarted.TryRemove(corr, out var already)) _ = Task.Run(already);
    }

    // "handoff" | "cancelled:<reason>" | "failed:<reason>" | null (not a terminal-for-us event)
    private static string? OutcomeOf(string kind, JsonElement e) => kind switch
    {
        "transition.handoff" => "handoff",
        "transition.cancelled" => "cancelled:" + Str(e, "reason"),
        "transition.failed" => "failed:" + Str(e, "reason"),
        _ => null,
    };

    // Wait for a transition's terminal outcome. "caller-cancelled" when ct fires, "timeout" after
    // timeoutMs (< 0 = no limit). Every 2 s it also asks the player's log for that corr, so a missed
    // event (reconnect gap) can't hang a wait; a player restart (new pid) ends it as failed.
    public static async Task<string> WaitCorr(string corr, CancellationToken ct, int timeoutMs)
    {
        if (_recent.TryGetValue(corr, out var r)) return r.outcome;
        // several waiters on one corr share one TCS;
        // Record removes it when the outcome lands
        var tcs = _waiters.GetOrAdd(corr, _ => new TaskCompletionSource<string>(TaskCreationOptions.RunContinuationsAsynchronously));
        if (_recent.TryGetValue(corr, out r)) { Record(corr, r.outcome); return r.outcome; }
        var client = C;
        int gen0 = client.Generation;
        var sw = Stopwatch.StartNew();
        while (true)
        {
            var done = await Task.WhenAny(tcs.Task, Task.Delay(2000, ct)).ConfigureAwait(false);
            if (done == tcs.Task) return await tcs.Task.ConfigureAwait(false);
            if (ct.IsCancellationRequested) return "caller-cancelled";
            if (timeoutMs >= 0 && sw.ElapsedMilliseconds >= timeoutMs) return "timeout";
            var polled = await Task.Run(() => Poll(client, corr, gen0)).ConfigureAwait(false);
            if (polled != null) { Record(corr, polled); return polled; }
        }
    }

    private static string? Poll(LiascapePlayerClient client, string corr, int gen0)
    {
        try
        {
            var logs = client.Call("logs", new Dictionary<string, object?> { ["corr"] = corr, ["kind_prefix"] = "transition." });
            if (client.Generation != gen0) return "failed:player restarted";
            foreach (var ev in logs.GetProperty("events").EnumerateArray())
                if (OutcomeOf(Str(ev, "kind"), ev) is { } o) return o;
            return null;
        }
        catch (LiascapePlayerException e) when (e.Code == "io") { return client.SocketExists ? null : "failed:player gone"; }
        catch (LiascapePlayerException) { return null; }
    }

    // ---- switches --------------------------------------------------------------------------------
    private static readonly string[] ImageExt = [".jpg", ".jpeg", ".png", ".webp", ".bmp", ".avif", ".jxl", ".tif", ".tiff"];
    // a still image the player shows (`kind: image`) — it never ends (the rotation's rules: rule.rs `PlayKind`)
    public static bool IsImagePath(string path) => ImageExt.Contains(Path.GetExtension(path).ToLowerInvariant());

    // B's create props: every setting the source plays with, as live properties — the
    // resolver's own per-source computation (`Desired`, every resolved prop) + path, kind and loop.
    // `target`: the screen ("all" or its id) the source is made for — its screen level.
    public static Dictionary<string, object?> SourceProps(string path, AppSettings s, string target = "all") =>
        SourceProps(path, s, Presets.LoadDirOf, target);

    // `loadDirOf`: the folder the player loads for a scene item (Presets.LoadDirOf; the self-test passes its own table)
    internal static Dictionary<string, object?> SourceProps(string path, AppSettings s, Func<string, string?> loadDirOf, string target = "all") =>
        SourceProps(path, s, loadDirOf, LevelFor(target));

    // `lv`: the screen level (LevelFor), once for a whole list of items
    internal static Dictionary<string, object?> SourceProps(string path, AppSettings s, Func<string, string?> loadDirOf, Lvl lv)
    {
        bool scene = PlayerHelper.IsScenePath(path); // a scene's play path is its item folder (.claude/rules/backend/library.md)
        var props = new Dictionary<string, object?>
        {
            ["path"] = path,
            ["kind"] = scene ? "scene" : IsImagePath(path) ? "image" : "video",
            ["loop"] = true,
        };
        // A preset is its own source (`path`: its identity for crash marks, rotation, /current, the loudness book) over
        // its base's folder (`scene_dir`), found at every play by Workshop id. Create-only, never a resolver value: a
        // `scene_dir` change restarts the source's worker, so a base found elsewhere meanwhile waits for the next play,
        // and a source's `loudness_key` (its audio configuration, folder-independent) stays its own.
        // Guard: player-selftest PresetSourceAssertions, adapter IT § presets
        if (scene && loadDirOf(path) is { } loadDir && FullPath(loadDir).TrimEnd('/') != FullPath(path).TrimEnd('/'))
        {
            props["scene_dir"] = loadDir;
            LogDroppedPresetImages(path);
        }
        // what the player shows while no worker frame exists (a crash before the first frame,
        // a broken scene — docs/player/modules/scene-crash-policy.md); the video-only props are stored, no effect
        if (scene && LibraryService.PreviewImageOf(path) is string preview) props["preview"] = preview;
        // the scene's loudness measured over its earlier plays of its current audio configuration (`loudness_key`, a
        // resolver value), else that configuration's estimate (10 s of play): this source continues it (create only —
        // never a resolver value: a live source already holds that measurement plus its own play since; a key change
        // sends the new configuration's with it — ResolveNow)
        var held = scene ? HoldOf(path) : null;
        if (scene && (held != null ? LibraryService.SceneLoudnessSeedOf(held.Was?.At(lv.Place)) : LibraryService.SceneLoudnessSeed(path, lv.Place)) is JsonElement seed) props["loudness_seed"] = seed;
        foreach (var (k, v) in Desired(path, () => s, PlayerHelper.IsMuted, null, item: false, lv)) props[k] = v;
        return props;
    }

    // (preset path, slot, value, why) already logged: SourceProps runs for every program item at every items push
    private static readonly ConcurrentDictionary<string, byte> _droppedImagesLogged = new();
    private static void LogDroppedPresetImages(string presetPath)
    {
        foreach (var (name, value, why) in SceneProperties.DroppedPresetImages(presetPath))
            if (_droppedImagesLogged.TryAdd($"{presetPath}\u001f{name}\u001f{value}\u001f{why}", 0))
                LiascapePlayerClient.Log($"preset {Path.GetFileName(presetPath.TrimEnd('/'))}: its file for '{name}' ({value}) is {why} — that slot shows its base's own texture");
    }

    // A program's `defaults`: what every new B of a rotation runs unless its
    // item says otherwise — the resolver's values with no item (the globals: volume, speed, decode/buffer settings, the
    // mute; no `af` — loudnorm is per item) + kind `video` and the Loop setting. `DesiredItem(path)` = what a new source
    // of `path` gets (SourceProps minus `path`); the program carries only the entries that differ from these.
    public static Dictionary<string, object?> DesiredGlobal(AppSettings s, string target = "all")
    {
        var d = new Dictionary<string, object?> { ["kind"] = "video", ["loop"] = true };
        foreach (var (k, v) in Desired(null, () => s, PlayerHelper.IsMuted, null, item: false, LevelFor(target))) d[k] = v;
        return d;
    }

    public static Dictionary<string, object?> DesiredItem(string path, AppSettings s, string target = "all") => DesiredItem(path, s, LevelFor(target));

    internal static Dictionary<string, object?> DesiredItem(string path, AppSettings s, Lvl lv)
    {
        var d = SourceProps(path, s, Presets.LoadDirOf, lv);
        d.Remove("path");
        return d;
    }

    private static string HwDec(AppSettings s) => string.IsNullOrWhiteSpace(s.HwDec) ? "no" : s.HwDec.Trim();

    // ---- a scene's normalization is set ONCE per play ---------------------------------------------------------
    // docs/decisions.md § "Set scene normalization once per play": no real-time normalization that changes every
    // second; measure 60 s and use that for the rest of the scene. Each live scene
    // source keeps the `gain.normalize` it started with — its pin (`_normPins`, by source id; the queue's worker) —
    // through every resolver pass: a refinement of the stored loudness (the reports every further 60 s, an estimate
    // landing) moves the index, i.e. the NEXT play's value, never this one's. A pin changes only on:
    //  - the window landing (LandSceneNormalize): the report that completes the configuration's first 60 s of audible
    //    play (`WindowReached`) re-pins every live source of the scene to the measured value — at most once per play,
    //    and only for a play that started without a complete measurement (until then it plays at its estimate, else
    //    at unity);
    //  - the user's own changes: normalization on/off or its target (the pin's settings differ), a property commit
    //    that changes the scene's audio configuration (`loudness_key` sent by a `sceneprops` pass: another sound).
    // First sight of a source (no pin yet: created since, or this backend restarted) pins what it RUNS (`have`, its
    // create value) — not the index, which may have moved since its create (the stopped play's end report).
    public sealed record NormalizePin(string Path, double Db, bool On, double Target);
    public static NormalizePin PinNormalize(NormalizePin? pin, string path, double? running, double indexDb, AppSettings s, bool repin)
    {
        bool same = pin != null && pin.Path == path;
        if (!repin && same && pin!.On == s.NormalizeAudio && pin.Target == s.NormalizeTargetLufs) return pin;
        double db = !repin && !same && running is double r ? r : indexDb;
        return new NormalizePin(path, db, s.NormalizeAudio, s.NormalizeTargetLufs);
    }
    private static readonly Dictionary<string, NormalizePin> _normPins = new();
    // the same for `loudness_lufs` (`Db` holds the LUFS)
    private static readonly Dictionary<string, NormalizePin> _loudPins = new();
    private static readonly object _pinLock = new();
    private static readonly IReadOnlySet<string> NormalizeOnly = new HashSet<string> { "gain.normalize" };

    // The window landing: every live source of `path` in the configuration measured (`key`; a scene set per screen may play
    // another one elsewhere) re-pinned to its stored value, ramped. Coalescible per item; Fresh (a source created since the
    // last read is pinned from the index too).
    public static void LandSceneNormalize(string path, string key) =>
        QueueBatch("normland:" + key, FullPath(path), paths =>
            ResolveNow(new Req { Items = paths, OnlyItems = true, Props = NormalizeOnly, Fresh = true, RepinNormalize = true, RepinKey = key }));

    // A scene's `gain.normalize` (dB) under `s`: its learned loudness (LibMeta.LoudnessI, the player's
    // `scene.loudness`) brought to NormalizeTargetLufs — like the video loudnorm's linear mode, never boosted past
    // −1.5 dBFS at its sample peak (a plain gain has no limiter), clamped to −60…+24 dB. 0 = off / not learned
    // yet. NoAudio doesn't zero it: the stream is silent anyway, and un-muting then comes back at the right level.
    public const double NormalizePeakCeilingDb = -1.5;
    public static double SceneNormalizeDb(LibMeta? meta, AppSettings s)
    {
        if (!s.NormalizeAudio || meta?.LoudnessI is not double i || !double.IsFinite(i)) return 0.0;
        double g = s.NormalizeTargetLufs - i;
        if (meta.LoudnessTP is double peak && double.IsFinite(peak)) g = Math.Min(g, NormalizePeakCeilingDb - peak);
        return Math.Round(Math.Clamp(g, -60.0, 24.0), 3);
    }

    // How loud `path` plays at full volume by what is measured, its normalization in (`loudness_lufs`): what "Loudest" of
    // "Sound from" compares, the volumes on top of it. Not measured yet (or no item): as if at the normalization target,
    // so its volume alone places it. A silent track: SilentLufs, no sound for "Sound from".
    // Guard: player-selftest ScreenSoundAssertions
    public const double SilentLufs = -120;
    internal static double LoudnessLufs(string? path, LibMeta? meta, AppSettings s)
    {
        double target = Math.Clamp(double.IsFinite(s.NormalizeTargetLufs) ? s.NormalizeTargetLufs : -14, -70, 0);
        if (meta?.LoudnessSkip == true) return SilentLufs;
        if (path == null || meta?.LoudnessI is not double i || !double.IsFinite(i)) return target;
        if (PlayerHelper.IsScenePath(path)) return Math.Round(i + SceneNormalizeDb(meta, s), 2);
        double gain = s.NormalizeAudio && LibraryService.LoudnessOf(meta) is { } m ? LibraryService.LoudnormGainDb(m, target) : 0;
        return Math.Round(i + gain, 2);
    }

    private static readonly IReadOnlySet<string> LoudnessOnly = new HashSet<string> { "loudness_lufs" };

    // `path`'s loudness landed with normalization off: its next play's, and a silent track's live source at once.
    public static void ApplyLoudness(string path)
    {
        QueueBatch("loudness", FullPath(path), paths => ResolveNow(new Req { Items = paths, OnlyItems = true, Props = LoudnessOnly }));
        LiascapePlayerProgram.PushItem(path);
    }

    // What starts to play, by the backend or a rotation on its own, is measured if its file was replaced since it was. With
    // screens of their own, even with normalization off (which measures the whole library):
    // "Loudest" compares it and a silent track is passed over. One ffmpeg
    // over the audio alone per library file, once (one outside the library has nowhere to keep the result). Never under NoAudio.
    private static void MeasureShown()
    {
        if (SettingsService.Load() is not { NoAudio: false } s || !s.NormalizeAudio && LiascapePlayerScreens.OwnTargets().Count == 0) return;
        foreach (var path in ShownByTarget().Values)
            if (path != null && !PlayerHelper.IsScenePath(path) && !IsImagePath(path) && LibraryStore.Locate(path) != null) _ = LibraryService.EnsureLoudnessAsync(path);
    }

    // `gain.normalize` changes as a ramp, never a step (a loudness landing mid-play, a target change) — long
    // enough to be inaudible as a jump, short enough to read as "applied at once".
    public const int NormalizeRampMs = 500;

    // Loudness normalization for `path` under `s`: unmeasured →
    // no filter now + a background measure for next time.
    private static string? NormalizeAf(string path, AppSettings s)
    {
        if (!s.NormalizeAudio || s.NoAudio || PlayerHelper.IsScenePath(path)) return null;
        var af = LibraryService.LoudnormAf(path, s.NormalizeTargetLufs);
        if (af == null) _ = LibraryService.EnsureLoudnessAsync(path);
        return af;
    }

    // ---- the file a source has open ---------------------------------------------------------------
    // The player opens a video once and loops that open file: one replaced at its path plays on, and the new file is opened
    // by the next source of it (or this one, reopened after a low-VRAM hold or a player restart). So the new file's loudness
    // isn't this source's: after a loud file is replaced by a quiet one, its gain would be a boost of the loud sound.
    // A source opened (`source.ready`) before its file last changed keeps the gain of the file it opened: that file's
    // loudness under the settings of now, else (not known: another backend measured) the gain it runs.
    // A change that isn't a replacement (rights, a write in place) counts as one: the gain waits for the next load.
    // Guard: adapter IT § normalization
    private static readonly ConcurrentDictionary<string, DateTime> _openedAt = new();   // source id → when
    private static readonly ConcurrentDictionary<string, (string Path, LibraryService.Loudness? L)> _opened = new(); // …and how loud that file is
    private static readonly ConcurrentDictionary<string, byte> _openBefore = new();     // sources found with the earlier file

    private static void NoteOpened(string kind, JsonElement e)
    {
        var at = e.TryGetProperty("t_wall", out var w) && w.TryGetDateTimeOffset(out var t) ? t.UtcDateTime : DateTime.UtcNow;
        var ids = new List<string>();
        if (kind == "source.ready") ids.Add(Str(e, "id"));
        else if (e.TryGetProperty(kind == "vram.released" ? "reopened" : "sources", out var re) && re.ValueKind == JsonValueKind.Array)
            ids.AddRange(re.EnumerateArray().Select(x => x.GetString() ?? ""));
        bool again = false;
        foreach (var id in ids)
        {
            _openedAt[id] = at;
            if (!_openBefore.TryRemove(id, out _)) continue;
            _opened.TryRemove(id, out _);
            lock (_pinLock) _loudPins.Remove(id);
            again = true;
        }
        if (again) ApplyEffective(); // it has the new file now
    }

    private static bool OpenedBefore(LiascapePlayerClient client, string id, string path)
    {
        if (!_openedAt.TryGetValue(id, out var at)) at = OpenedAtOf(client, id);
        // not there now: what was known of it stands
        bool before = FileStamp.ChangedAt(path) is { } changed ? changed > at : _openBefore.ContainsKey(id);
        if (!before)
        {
            _openBefore.TryRemove(id, out _);
            _opened[id] = (path, LibraryService.ReadLoudness(path));
        }
        else if (_openBefore.TryAdd(id, 0) && !(_opened.TryGetValue(id, out var o) && o.Path == path))
            _opened[id] = (path, LibraryService.LoudnessBefore(path));
        return before;
    }

    // opened before this backend listened: the player's own log says when. One it no longer has (a source playing for days)
    // may be as old as the player
    private static DateTime OpenedAtOf(LiascapePlayerClient client, string id)
    {
        var at = DateTime.MaxValue;
        try { if (client.PlayerPid is int pid) using (var p = System.Diagnostics.Process.GetProcessById(pid)) at = p.StartTime.ToUniversalTime(); }
        catch (Exception e) when (e is ArgumentException or InvalidOperationException or System.ComponentModel.Win32Exception) { }
        try
        {
            var logs = client.Call("logs", new Dictionary<string, object?> { ["kind_prefix"] = "source.ready", ["limit"] = 10000 }, LiascapePlayerClient.QuickMs);
            if (logs.TryGetProperty("events", out var evs) && evs.ValueKind == JsonValueKind.Array)
                foreach (var e in evs.EnumerateArray())
                    if (Str(e, "id") == id && e.TryGetProperty("t_wall", out var w) && w.TryGetDateTimeOffset(out var t)) at = t.UtcDateTime;
        }
        catch (LiascapePlayerException e) { LiascapePlayerClient.Log($"logs failed — {e}"); return at; } // asked again at the next pass
        return _openedAt.GetOrAdd(id, at);
    }

    private static object OfOpened(string id, string path, string prop, object? runs, object now, AppSettings s)
    {
        var l = _opened.TryGetValue(id, out var o) ? o.L : null;
        if (prop == "loudness_lufs")
            return l is { } f ? LoudnessLufs(path, new LibMeta { LoudnessI = f.I, LoudnessTP = f.TP, LoudnessLRA = f.LRA, LoudnessThresh = f.Thresh }, s) : runs ?? now;
        if (!s.NormalizeAudio || s.NoAudio) return "";
        return l is { } m && double.IsFinite(m.I) ? LibraryService.LoudnormAf(m, s.NormalizeTargetLufs) : runs ?? "";
    }

    private static void ForgetOpenedAll()
    {
        // one that held the earlier file has the new one now: nor its loudness for "Sound from"
        lock (_pinLock) foreach (var id in _openBefore.Keys) _loudPins.Remove(id);
        _openedAt.Clear(); _opened.Clear(); _openBefore.Clear();
    }

    private static void ForgetOpened(Dictionary<string, Dictionary<string, object?>> live)
    {
        foreach (var (id, at) in _openedAt)
            if (!live.ContainsKey(id) && DateTime.UtcNow - at > TimeSpan.FromMinutes(1)) // (one the read was too early for)
            {
                _openedAt.TryRemove(id, out _); _opened.TryRemove(id, out _); _openBefore.TryRemove(id, out _);
            }
    }

    // ---- in-place upgrade -----------------------------------------------------------------------
    // A player older than its binary (rebuilt, reinstalled) restarts onto it with its snapshot
    // (LiascapePlayerClient.UpgradeInPlace): before every switch (Switch above), and from this 10 s check
    // while nothing is switching — never across an armed align:end switch (the restart would drop it
    // and the rotation would switch early, failure path), so an advance-on-end playlist upgrades at
    // its next switch. Queued: ordered with switches, so one queued before the check runs first.
    private static System.Threading.Timer? _upgradeWatch;
    public static void StartUpgradeWatch() => _upgradeWatch ??= new System.Threading.Timer(_ => UpgradeWatchTick(), null, 10_000, 10_000);

    private static void UpgradeWatchTick()
    {
        AudioMonitor.ReconcileEngine();
        var client = C;
        if (client.PlayerPid == null && !client.Reachable()) return; // a player started before this backend: learn its pid
        if (client.StaleReason() == null) return;
        QueueEssential(() =>
        {
            if (client.StaleReason() is not string why || Switching(client)) return;
            client.UpgradeInPlace(why);
            InvalidateSources();
        });
    }

    // A rotation program switches inside the player, and under advance-on-end its next end-of-video
    // switch is armed right after each handoff — the 10 s check never finds a quiet moment. So at each program commit
    // (`program.current`): once its effect handed off — only an ARMED switch left, which the program's snapshot re-arms
    // for A's end after the restart (docs/player/modules/programs.md § Persistence) — a stale player is upgraded.
    private static int _upgradeAtCommit;
    public static void UpgradeAfterCommit()
    {
        var client = C;
        if (client.StaleReason() == null || Interlocked.Exchange(ref _upgradeAtCommit, 1) == 1) return;
        _ = Task.Run(async () =>
        {
            try
            {
                for (int i = 0; i < 150 && Running(client); i++) await Task.Delay(100).ConfigureAwait(false);
                await QueueEssential(() =>
                {
                    if (client.StaleReason() is not string why || Running(client)) return;
                    client.UpgradeInPlace(why + " — at a rotation's switch");
                    InvalidateSources();
                }).ConfigureAwait(false);
            }
            finally { Interlocked.Exchange(ref _upgradeAtCommit, 0); }
        });
    }

    // a transition past its arming and not done (scheduled / waiting_ready / running / handoff); unknown → yes
    private static bool Running(LiascapePlayerClient client)
    {
        try
        {
            var st = client.Call("state", null, LiascapePlayerClient.QuickMs);
            return st.TryGetProperty("transitions", out var t) && t.ValueKind == JsonValueKind.Array
                && t.EnumerateArray().Any(x => Str(x, "phase") is not ("waiting_start" or "done"));
        }
        catch (LiascapePlayerException) { return true; }
    }

    // any transition not yet done (armed, waiting, running, handing off), or a program armed for its end or
    // switching; unknown → treated as yes
    private static bool Switching(LiascapePlayerClient client)
    {
        try
        {
            var st = client.Call("state", null, LiascapePlayerClient.QuickMs);
            return (st.TryGetProperty("transitions", out var t) && t.ValueKind == JsonValueKind.Array
                    && t.EnumerateArray().Any(x => Str(x, "phase") != "done"))
                || (st.TryGetProperty("programs", out var pr) && pr.ValueKind == JsonValueKind.Array
                    && pr.EnumerateArray().Any(x => Str(x, "phase") is "armed" or "switching"));
        }
        catch (LiascapePlayerException) { return true; }
    }

    // `transition {outputs:"out:*", to:{path, props}, effect from Pick(tcfg) or null (cut), method, align: now}`.
    // Returns the corr (or null when the player can't be reached / refused — logged with its hint).
    public static string? Switch(string path, AppSettings s, TransitionService.Config? tcfg, string target = "all")
    {
        try
        {
            var corr = SwitchCore(path, s, tcfg, target);
            // the sync ahead of it left the layout to it: put on by the next one
            if (corr == null && LiascapePlayerScreens.LayoutFor(target, Fit(s)) != null) _ = LiascapePlayerScreens.Sync();
            return corr;
        }
        finally { InvalidateSources(); } // a new B (and maybe an upgraded player): re-read the map next time
    }

    // Before anything that puts a wallpaper on screen (our switch, a program load — on the queue's worker): a running,
    // current player (an older build is upgraded in place first: A comes back as it was), its events subscribed, the
    // layer fit and each screen's scene frame rate asserted. null = no player could be started. `switchFollows`: the outputs
    // this caller surely gives another wallpaper next (LiascapePlayerClient.EnsureRunning); null = it may not.
    internal static LiascapePlayerClient? Ready(AppSettings s, string? switchFollows = null)
    {
        var client = C;
        if (!client.EnsureRunning(restore: false, sessionStart: false, switchFollows)) return null;
        // A comes back as it was, then switches — never across a pending transition or an armed program switch (the
        // restart would cut it and drop its timing): the 10 s check upgrades once it's quiet.
        // Guard: scripts/test-liascape-player-adapter.sh § "a rebuilt player binary" ("…not mid-transition")
        if (client.StaleReason() is string why && !Switching(client)) client.UpgradeInPlace(why);
        client.StartEvents();
        // a player just started (a Play or an apply while none ran): listen before anything switches, or its
        // `transition.started` goes by unheard and no page learns what plays. Subscribed already = no wait.
        // Guard: probe-plbar bar:playCold
        client.WaitSubscribed(1000);
        LiascapePlayerProgram.RetryLostDestroy(); // a rotation ended while no player ran, back from its snapshot
        if (_propsGen != client.Generation) AssertPlayerProps(client, s); // once per player process
        LiascapePlayerScreens.SyncIfNew(client, switchFollows: true); // each output's group and use, before anything targets a group
        // each main layer's fit (its screen's, else VideoScale), so a hotplugged output or a restarted player matches
        AssertFits(client, s);
        LiascapePlayerProgram.SendMoves(client); // before the program a Play loads next
        return client;
    }

    // A program (LiascapePlayerProgram) owns what shows from here: no backend switch to put back after a restart.
    internal static void ForgetIntent(string target = "all") => SetIntent(target, null);

    private static string? SwitchCore(string path, AppSettings s, TransitionService.Config? tcfg, string target)
    {
        if (Ready(s, OutputsOf(target)) is not { } client)
        {
            if (C.IsStalled) Lost(path, "not answering", target);
            return null;
        }
        var req = new Dictionary<string, object?>
        {
            ["outputs"] = OutputsOf(target),
            ["to"] = SourceProps(path, s, target),
            ["align"] = "now",
        };
        var pick = tcfg is { Enabled: true } ? TransitionService.Pick(tcfg) : null;
        if (pick is { } p)
        {
            req["effect_id"] = p.effectId;
            req["params"] = p.uniforms;
            req["duration_ms"] = p.durationMs;
            req["method"] = p.method;
        }
        else req["effect_id"] = null; // cut: 30 ms ramp A down, swap, 30 ms ramp B up
        var layout = LiascapePlayerScreens.LayoutFor(target, Fit(s));
        if (layout is { } l) { req["spans"] = l.Spans; if (l.Fit != null) req["fit"] = l.Fit; }
        _requesting = path; // its `transition.scheduled` is ours, even when it beats the reply
        try { return Requested(client.Call("transition", req), path, target, layout?.Spans); }
        catch (LiascapePlayerException e) when (e.Code == "no_such_effect" && pick != null)
        {
            LiascapePlayerClient.Log($"effect {pick.Value.effectId} not in liascape-player's catalogue ({e.Hint}) → cut");
            req["effect_id"] = null;
            req.Remove("params"); req.Remove("duration_ms"); req.Remove("method");
            try { return Requested(client.Call("transition", req), path, target, layout?.Spans); }
            catch (LiascapePlayerException e2) { LiascapePlayerClient.Log($"transition to {Path.GetFileName(path)} failed — {e2}"); return null; }
        }
        catch (LiascapePlayerException e) when (e.Code == "timeout")
        {
            Lost(path, e.Message, target);
            return null;
        }
        catch (LiascapePlayerException e) { LiascapePlayerClient.Log($"transition to {Path.GetFileName(path)} failed — {e}"); return null; }
        finally { _requesting = null; }
    }

    // A switch the stall swallowed (above, `LostToStall`).
    private static void Lost(string path, string why, string target)
    {
        SetIntent(target, new Intent(path, null));
        LostToStall($"switch to {Path.GetFileName(path)} ({why})");
    }

    // The outputs a switch for `target` goes to. All's is `out:*` while no screen has its own wallpaper (a single screen,
    // or every screen following All: exactly as without screens), else every output following All.
    private static string OutputsOf(string target) =>
        target != "all" ? LiascapePlayerScreens.Alias(target)
        : LiascapePlayerScreens.OwnTargets().Count == 0 ? "out:*" : LiascapePlayerScreens.Alias("all");

    private static string? Requested(JsonElement res, string path, string target, Dictionary<string, int[]?>? spans)
    {
        var corr = Str(res, "corr");
        if (corr.Length == 0) return null;
        _lastCorr = corr;
        _lastCorrOf[target] = corr;
        _corrTarget[corr] = target;
        SetIntent(target, new Intent(path, corr));
        // its failure or cancellation can beat this reply (the event thread): then it never becomes what a restart puts
        // back. Record clears it the other way round; set-then-check on both sides, so one of them sees the other.
        if (_recent.TryGetValue(corr, out var done) && done.outcome != "handoff") ClearIntentOf(corr);
        LayoutSent(corr, spans);
        return corr;
    }

    // The switches of ours that bring a layout (LiascapePlayerScreens.LayoutFor), by corr, until B shows in it (an effect
    // from its start, a cut from its handoff: it fades A's sound out for 30 ms first, the old picture still up) or they end.
    // Then the screens are synced again: one that failed left the layout to be set, and a screen that only stays in the
    // shrunk picture gets its own fit, which the switch can't name. The screens rearranged while it waits: PutLayout.
    // Guards: player-selftest ScreenLayoutAssertions, adapter IT § "screens: one picture across the screens"
    private static readonly ConcurrentDictionary<string, Dictionary<string, int[]?>> _layoutOf = new();

    // whether one of them gives a screen a part of the picture
    internal static bool PartsToCome => _layoutOf.Values.Any(l => l.Values.Any(p => p != null));

    // for the self-test, whose stand-in players leave switches unended
    internal static void ForgetLayouts() => _layoutOf.Clear();

    internal static void LayoutSent(string corr, Dictionary<string, int[]?>? spans)
    {
        if (spans == null || corr.Length == 0) return;
        _layoutOf[corr] = spans;
        if (_startedAt.TryGetValue(corr, out var started) && !started.Cut || _recent.ContainsKey(corr)) LayoutOver(corr); // the event beat the reply
    }

    private static void LayoutOver(string corr)
    {
        if (!_layoutOf.TryRemove(corr, out _)) return;
        _ = QueueSet("screens:laid", () =>
        {
            LiascapePlayerScreens.SyncNow(C);
            if (C.SocketExists) AssertFits(C, SettingsService.Load());
        });
    }

    // Whether one of them is still to show (in `st`, a `state` read) with other parts than the player has. One with the
    // same parts is no reason to wait: what is set now shows now. `corr`, `brings`: the newest still to show, "" for none.
    internal static bool LayoutWaits(JsonElement st, out string corr, out Dictionary<string, int[]?> brings)
    {
        (corr, brings) = ("", []);
        bool waits = false;
        if (_layoutOf.IsEmpty || !st.TryGetProperty("transitions", out var trs) || trs.ValueKind != JsonValueKind.Array) return false;
        foreach (var t in trs.EnumerateArray()) // in the order they were asked for
        {
            if (Str(t, "phase") is not ("scheduled" or "waiting_ready" or "waiting_start" or "running")
                || !_layoutOf.TryGetValue(Str(t, "corr"), out var b)) continue;
            (corr, brings) = (Str(t, "corr"), b);
            waits |= !LiascapePlayerScreens.IsLaid(b);
        }
        return waits;
    }

    // A one-shot process about to exit: a switch that changes the layout still has it to finish once it shows (LayoutOver).
    public static void WaitLayout(int ms)
    {
        for (var sw = Stopwatch.StartNew(); _layoutOf.Values.Any(l => !LiascapePlayerScreens.IsLaid(l)) && sw.ElapsedMilliseconds < ms;) Thread.Sleep(20);
    }

    internal static string Fit(AppSettings s) =>
        string.Equals(s.VideoScale, "fit", StringComparison.OrdinalIgnoreCase) ? "fit" : "fill";

    // Switch, then wait for ITS outcome: "handoff" | "cancelled:<why>" | "failed:<why>" | "unreachable"
    // | "caller-cancelled" (ct fired → `cancel {corr}` sent; an `unsupported` reply = it had already
    // handed off). `onStarted` runs once (on the thread pool) if the
    // switch reaches Running — never for one cancelled / superseded / failed before that; a missed
    // `transition.started` event (a reconnect gap) → just the terminal outcome, as without it.
    public static async Task<string> SwitchAndWait(string path, AppSettings s, TransitionService.Config? tcfg, CancellationToken ct,
        Action? onStarted = null)
    {
        var client = C;
        if (!await Task.Run(() => client.EnsureRunning(restore: false, sessionStart: false, OutputsOf("all"))).ConfigureAwait(false)) return "unreachable";
        client.StartEvents();
        client.WaitSubscribed(2000); // so the handoff event can't slip past before we listen (the poll covers it anyway)
        if (ct.IsCancellationRequested) return "caller-cancelled";
        var corr = await QueueEssential(() => Switch(path, s, tcfg)).ConfigureAwait(false); // ordered with queued stop/sets; never dropped
        if (corr == null) return "failed:request refused";
        if (onStarted == null) return await WaitSwitch(client, corr, ct).ConfigureAwait(false);
        WhenStarted(corr, onStarted);
        try { return await WaitSwitch(client, corr, ct).ConfigureAwait(false); }
        finally { _onStarted.TryRemove(corr, out _); }
    }

    private static async Task<string> WaitSwitch(LiascapePlayerClient client, string corr, CancellationToken ct)
    {
        const int bound = 60_000;
        string outcome = await WaitCorr(corr, ct, bound).ConfigureAwait(false);
        if (outcome == "timeout")
        {
            LiascapePlayerClient.Log($"switch {corr} not handed off within {bound} ms — cancelling it");
            try { client.Call("cancel", new Dictionary<string, object?> { ["corr"] = corr }); }
            catch (LiascapePlayerException) { } // already handed off / superseded meanwhile
            InvalidateSources();
        }
        if (outcome == "caller-cancelled")
        {
            try { client.Call("cancel", new Dictionary<string, object?> { ["corr"] = corr }); }
            catch (LiascapePlayerException e) when (e.Code is "no_such_node" or "unsupported") { } // superseded / already handed off
            catch (LiascapePlayerException e) { LiascapePlayerClient.Log($"cancel {corr} failed — {e}"); }
            InvalidateSources();
        }
        return outcome;
    }

    // Completes on `transition.handoff` of this switch; false on cancel / failure.
    public static async Task<bool> SwitchAndWaitHandoff(string path, AppSettings s, TransitionService.Config? tcfg, CancellationToken ct) =>
        await SwitchAndWait(path, s, tcfg, ct).ConfigureAwait(false) == "handoff";

    public static void Stop()
    {
        var client = C;
        _intent = new Intent(null, null); // nothing shows from here (a restart's snapshot can't bring one back)
        // nor on a screen of its own: a replug or a restart puts nothing back there, its saved session neither (ReconcileOwn)
        _ownIntent.Clear();
        foreach (var id in LiascapePlayerScreens.OwnTargets()) _ownIntent[id] = new Intent(null, null);
        _lastCur = null;
        if (client.SocketExists && client.TryCall("stop", null, LiascapePlayerClient.QuickMs) == null && client.IsStalled) // item 6
            LostToStall("stop");
        InvalidateSources();
    }

    // ---- the effective-settings resolver (player-adapter.md § Targeting) ---------------------------
    // ONE function decides which live source runs which value of every setting; every path that puts a
    // setting on the player goes through it (`ResolveNow`). Before, each path picked its own targets and
    // values, and they disagreed: normalization reached `cur:*` only, a `srcs:*` broadcast put the
    // playing item's volume/speed on the other side of an effect for a round trip, the volume key pushed
    // the new global over a playing override.
    //
    // INPUTS — all read when the pass RUNS (a coalesced pass applies the newest state, never a value
    // captured when it was queued):
    //   • the live sources: the source map (full item path → source ids — every live media source: on
    //     screen, either side of an effect, a pending B, a parked one; no colour/snapshot) + what each runs
    //     (its graph values) + every main layer's `fit`;
    //   • the settings (`SettingsService.Load()`), each item's overrides + loudness (its `index.json`
    //     entry), the mute (`PlayerHelper.IsMuted`, user + auto combined);
    //   • the request (`Req`): `Items` (+ `PlayingItem` = the item `cur:*` shows, resolved when it runs) —
    //     the items its transient values belong to, and with `OnlyItems` the only sources it touches;
    //     transient values (`ItemGainDb`/`ItemSpeed` for those items, `GlobalGainDb`/`GlobalSpeed` for the
    //     global — a drag preview's or an mpv literal's, never persisted); `Props` (only these; null = all);
    //     `Fresh` (diff against a new `state` read, else the cached values); `Force` (send even if equal).
    // OUTPUT per source (`Desired` — the same computation `SourceProps` gives a NEW source):
    //   gain.user = VolumeDb(transient item ?? its override there ?? its override ?? transient screen ?? its screen's ?? transient global ?? Volume)
    //   speed     = clamp(transient item ?? its override there ?? its override ?? transient screen ?? its screen's ?? transient global ?? Speed, 0.1, 4)
    //               (its screen: the own screen every output showing the source belongs to — Lvl, ScreenRules.LevelOf)
    //   ("there": a wallpaper set per screen, LibMeta.At its screen's id, else "all"; its scene_props, and with them its
    //    loudness_key and gain.normalize, the same way. A follower's source is All's, never split: Lvl.Place)
    //   gain.screen = −96 for a muted screen or one the "First screen" rule leaves unheard, else 0
    //   af        = its OWN item's fixed normalization gain at the target (LoudnormAf; "" off / NoAudio / unmeasured — kicks a measure)
    //   gain.normalize (scenes only) = SceneNormalizeDb(its learned loudness, the target) — 0 off / not
    //               learned yet — for a NEW source; a live one keeps its pin (NormalizePin: set once per play —
    //               the window landing, the user's normalization settings, a property commit's new configuration);
    //               sent as `animate` over NormalizeRampMs (never a step)
    //   no_audio, hwdec, cache, demuxer_max_mib, demuxer_back_mib = the global settings; fps_cap = its screen's ?? VideoFpsCap
    //   gain.mute = −96 when muted, else 0
    //   + the layer: lay:<c>:main.fit = one picture's fit on its part of it, else its screen's ?? VideoScale (Fresh passes only; one `lay:*` set while no screen has its own)
    //   Not resolved: `loop` (a single wallpaper's source is created with loop: true; under a rotation the program
    //   owns it) and `player.paused` (the player is its authority, I3).
    // DIFF: each desired value against what the source runs — the graph values of a `state` read (Fresh)
    //   or the value cache (the last read + every `set` made since, dropped with the map). Numbers within
    //   1e-4, strings/bools exact; only a differing value is sent: `set <id>.<prop>`, one per source —
    //   never a broadcast — and gain.mute as `animate` over 30 ms (never a step; a setting slot, so it
    //   lands while paused too). A gain.mute mid-ramp can read as its old value, so a mute CHANGE always
    //   sends (`Force`). A source gone meanwhile (`no_such_node`) → the map is re-read once; no answer →
    //   the pass gives up (ReapplyAll re-applies when the player answers again).
    // CALLERS — queue key → what they pass (every one coalescible: the newest pass per key wins):
    //   /settings (`PlayerHelper.ApplyEffectiveLive`), the volume key on the global, normalization, a
    //     video's loudness measurement landing → `ApplyEffective()`: "resolve", every source, every prop, Fresh.
    //   a scene's window landing (its configuration's first complete loudness report) → `LandSceneNormalize(path)`:
    //     batch "normland", its sources only, gain.normalize re-pinned from the index, Fresh.
    //   a restart / the stall breaker closing → `ReapplyAll()`: "reapply", the same + log + count.
    //   /library/volume|speed, the volume key on an item's own volume (`ApplyOverrideLive`) →
    //     `ApplyOverride(path)`: batch "override" (every item queued since the pending one ran), those
    //     items' sources only, gain.user + speed, cached.
    //   /preview {paths} (the modal's drag) → `Preview`: "preview:<prop>:<paths>", only those items'
    //     sources, the dragged prop, the dragged value as their transient, cached — ONE `set` per source
    //     per value, nothing persisted (no paths → the playing item).
    //   /preview {global} (the Settings page's drag) → `PreviewGlobal`: "preview-global:<prop>", every
    //     source, the dragged prop, the dragged value as the transient GLOBAL (an overridden item keeps
    //     its own), cached.
    //   an mpv volume/speed literal (`/volume {value}`) → `Mpv`: "set:<prop>", every source, that prop,
    //     the literal as the PLAYING item's transient (every other source its own), cached.
    //   a mute change (SetMute / SetUserMute → mpv `mute`) → `Mpv`: "set:gain.mute", every source,
    //     gain.mute, Force, cached map.
    //   a new source (`Switch`) → `SourceProps(path)` = `Desired(path)` + path, kind, loop.
    private sealed record Req
    {
        public IReadOnlyCollection<string>? Items { get; init; } // item paths the transient values belong to
        public bool PlayingItem { get; init; }                    // …or the playing item (cur:*), when it runs
        public bool OnlyItems { get; init; }                      // touch only those items' sources
        public double? ItemGainDb { get; init; }
        public double? ItemSpeed { get; init; }
        public double? GlobalGainDb { get; init; }
        public double? GlobalSpeed { get; init; }
        public string? ScreenId { get; init; }                    // the screen ScreenGainDb / ScreenSpeed are for (a drag)
        public double? ScreenGainDb { get; init; }
        public double? ScreenSpeed { get; init; }
        public string? Place { get; init; }                       // the item's sources there alone ("all" or a screen's id; null = everywhere)
        public IReadOnlyDictionary<string, JsonElement>? ItemSceneProps { get; init; } // a scene-property drag (WE values)
        public IReadOnlySet<string>? Props { get; init; }         // null = every resolved prop (+ fit)
        public bool Fresh { get; init; }                          // diff against a new `state` read
        public bool Force { get; init; }                          // send even when the source already runs it
        public bool RepinNormalize { get; init; }                 // the items' gain.normalize from the index (a window landing)
        public string? RepinKey { get; init; }                    // …the ones in this audio configuration alone
        public bool RepinOnKeyChange { get; init; }               // …for a source whose loudness_key this pass changes (a property commit)
        public SceneHold? Ended { get; init; }                    // the item's hold this pass ends (a drag since its last save stays)
    }

    private static readonly IReadOnlySet<string> GainUser = new HashSet<string> { "gain.user" };
    private static readonly IReadOnlySet<string> SpeedOnly = new HashSet<string> { "speed" };
    private static readonly IReadOnlySet<string> PerItem = new HashSet<string> { "gain.user", "speed" };
    private static readonly IReadOnlySet<string> MuteOnly = new HashSet<string> { "gain.mute" };

    private const string PlayerNode = "player"; // its id in the graph (a node id, not a field of `state`)

    // On the queue's worker: the player's own settings and every live source onto the values now, only what differs
    // (LiascapePlayerProgram.FirstMet)
    internal static void SyncLive()
    {
        var client = C;
        if (client.TryCall("state", null, LiascapePlayerClient.QuickMs) is { } st
            && st.TryGetProperty("graph", out var g) && g.ValueKind == JsonValueKind.Object && g.TryGetProperty(PlayerNode, out var held)
            && held.ValueKind == JsonValueKind.Object)
            AssertPlayerProps(client, SettingsService.Load(), held); // no answer: the next switch brings them (Ready)
        ResolveNow(new Req { Fresh = true });
    }
    // …the live sources' mute alone (PlayerProgram.Reconcile)
    internal static void SyncMute() => ResolveNow(new Req { Props = MuteOnly, Fresh = true });
    private static readonly IReadOnlySet<string> ScenePropsOnly = new HashSet<string> { "scene_props" };
    private static readonly IReadOnlySet<string> SceneConfig = new HashSet<string> { "scene_props", "loudness_key", "gain.normalize" };
    private static readonly IReadOnlySet<string> SceneLoudnessProps = new HashSet<string> { "loudness_key", "gain.normalize" };

    // ---- a scene option changed: its picture at once, its sound once its loudness is known ------------------------
    // `/library/scene-props`: the save, between HoldSceneSound and ApplySceneProps. The scene's sound is re-planned
    // (`liascape-player scene-loudness --props`: ~1 ms + the spawn from the per-file cache, seconds for a sound never
    // measured) and no sound may play at another configuration's level, so from before the save until that plan is stored
    // the item is held: a pass leaves the properties its sounds are bound to (SceneLoudnessPlanner.SoundProps) as each
    // source runs them, with its `loudness_key`, and a new source starts on the options and loudness from before the
    // change (`Was`). Every other option can't change the sound and goes out in the first pass.
    // The last change's plan stored → ONE pass: the held options, `loudness_key` + its configuration's `loudness_seed` (its
    // live measurement, else its estimate), `gain.normalize` ramped over 500 ms. An option whose override went (a reset)
    // gets its default sent (LWE has no reset; `WithResets`). Guard: player-selftest SceneOptionAssertions
    private sealed class SceneHold
    {
        public LibMeta? Was;
        public IReadOnlySet<string>? Sound; // null = not known (yet): every option waits
        public int Pending;                 // changes whose sound isn't planned yet
        public bool Saved;                  // one of them was saved: its end is a pass
        // a drag's values until its property is saved there, by place ("" = everywhere; a screen's own first): no pass reverts them
        public readonly Dictionary<string, Dictionary<string, JsonElement>> Dragged = new(StringComparer.Ordinal);
        public IEnumerable<KeyValuePair<string, JsonElement>> DraggedAt(string? place) =>
            new[] { place, "" }.Distinct().SelectMany(p => p != null && Dragged.TryGetValue(p, out var d) ? d : []);
    }
    private static readonly Dictionary<string, SceneHold> _sceneHolds = new(StringComparer.Ordinal); // by full path; its lock guards each hold too
    private static string PlaceKey(string path, string? place) => FullPath(path) + (place == null ? "" : "\u001f" + place);

    // Before the save. Each one is ended by one ApplySceneProps(held: true) or DropSceneSound.
    public static void HoldSceneSound(string path)
    {
        var was = LibraryStore.GetMeta(path);
        lock (_sceneHolds)
        {
            if (!_sceneHolds.TryGetValue(FullPath(path), out var h)) _sceneHolds[FullPath(path)] = h = new SceneHold { Was = was };
            h.Pending++;
        }
    }

    // Saved. `place`: the change was made there alone ("all" or a screen's id); null = everywhere. `held`: the save ran under
    // HoldSceneSound (without it, a source created meanwhile may start on the new options at the old loudness). `name`: the
    // one property saved; null = every one
    public static void ApplySceneProps(string path, string? place = null, bool held = false, string? name = null)
    {
        if (!held) HoldSceneSound(path);
        var full = FullPath(path);
        bool known;
        lock (_sceneHolds)
        {
            if (_sceneHolds.TryGetValue(full, out var h))
            {
                h.Saved = true;
                // what these drags ended on is saved (everywhere: over each place's own); another property's goes on
                foreach (var (at, d) in h.Dragged)
                    if (place != null && at != place) continue;
                    else if (name == null) d.Clear();
                    else d.Remove(name);
            }
            known = h?.Sound != null;
        }
        void Picture() => QueueSet("sceneprops:" + full, () => ResolveNow(new Req { Items = [path], OnlyItems = true, Props = ScenePropsOnly }));
        if (known) Picture();
        _ = Task.Run(() =>
        {
            try
            {
                if (!known && SceneLoudnessPlanner.SoundProps(path) is { } sound)
                {
                    lock (_sceneHolds) if (_sceneHolds.TryGetValue(full, out var h)) h.Sound = sound;
                    Picture();
                }
                Replan(path, place);
            }
            catch (Exception e) { LiascapePlayerClient.Log($"scene {Path.GetFileName(path)} re-plan failed: {e.Message}"); }
            DropSceneSound(path);
        });
    }

    // A change's sound is planned (or its save failed): the last one ends the hold, on the queue, so no pass sees it half.
    // None of them saved: no option changed, so none is sent (it would turn a drag back)
    public static void DropSceneSound(string path)
    {
        var full = FullPath(path);
        bool saved;
        lock (_sceneHolds)
        {
            if (!_sceneHolds.TryGetValue(full, out var h) || --h.Pending > 0) return;
            if (!(saved = h.Saved)) _sceneHolds.Remove(full);
        }
        if (!saved) { ApplySceneLoudness(path); return; } // an estimate that landed meanwhile, which its own pass kept back
        QueueEssential(() =>
        {
            SceneHold? h;
            lock (_sceneHolds)
            {
                if (!_sceneHolds.TryGetValue(full, out h) || h.Pending > 0) return; // changed again meanwhile: that one's plan ends it
                _sceneHolds.Remove(full);
            }
            ResolveNow(new Req { Items = [path], OnlyItems = true, Props = SceneConfig, RepinOnKeyChange = true, Ended = h });
            LiascapePlayerProgram.PushItem(path);
        });
    }

    internal static bool SceneChangesPending { get { lock (_sceneHolds) return _sceneHolds.Count > 0; } } // self-test
    private static SceneHold? HoldOf(string path) { lock (_sceneHolds) return _sceneHolds.GetValueOrDefault(FullPath(path)); }

    // A held item's `scene_props` for a source that runs `have`: its sounds' options as they are, the rest as `want` has
    // them; `dragged` names go whatever they are (the user hears what they drag, as with no change waiting).
    private static object HeldProps(object want, object? have, IReadOnlySet<string>? sound, IReadOnlySet<string> dragged)
    {
        if (want is not JsonElement { ValueKind: JsonValueKind.Object } w) return want;
        bool Waits(string name) => !dragged.Contains(name) && (sound == null || sound.Contains(name));
        var m = new SortedDictionary<string, object?>(StringComparer.Ordinal);
        foreach (var p in w.EnumerateObject()) if (!Waits(p.Name)) m[p.Name] = p.Value;
        if (have is JsonElement { ValueKind: JsonValueKind.Object } h)
            foreach (var p in h.EnumerateObject()) if (Waits(p.Name)) m[p.Name] = p.Value;
        return JsonSerializer.SerializeToElement(m);
    }

    private static readonly object _replanLock = new();
    private static void Replan(string path, string? place)
    {
        // changed everywhere: each place that has properties of its own has them over the changed ones
        foreach (var p in place != null ? [place] : SceneLoudnessPlanner.Places(LibraryStore.GetMeta(path))) ReplanAt(path, p);
    }

    private static void ReplanAt(string path, string? place)
    {
        lock (_replanLock)
        {
            var sw = Stopwatch.StartNew();
            if (SceneLoudnessPlanner.Estimate(path, place, background: false, CancellationToken.None, out var err) is not { } plan)
            {
                LiascapePlayerClient.Log($"scene {Path.GetFileName(path)} not re-planned ({err}) — its loudness configuration stays");
                return;
            }
            long planMs = sw.ElapsedMilliseconds;
            var (stored, applied, fpChanged) = SceneLoudnessPlanner.Store(path, place, plan);
            LiascapePlayerClient.Log($"scene {Path.GetFileName(path)} re-planned in {sw.ElapsedMilliseconds} ms (estimate {planMs} ms): {plan.Fingerprint}"
                + (fpChanged ? " (new configuration)" : "") + (applied ? ", applied changed" : ""));
            if (stored) Liascape.Web.SceneLoudnessOps.BroadcastItem(path);
        }
    }

    // A scene's estimate landed (the background queue — Web/SceneLoudnessOps): its live source(s) take its current
    // configuration's `loudness_key` (+ seed) and `gain.normalize` (ramped). Coalescible per item.
    public static void ApplySceneLoudness(string path)
    {
        QueueBatch("sceneloudness", FullPath(path), paths =>
            ResolveNow(new Req { Items = paths, OnlyItems = true, Props = SceneLoudnessProps }));
        LiascapePlayerProgram.PushItem(path);
    }

    // `/library/scene-props/preview` (the modal's drag twin, nothing persisted): `values` over the saved overrides,
    // on that item's source(s) only. Coalescible per item + property set.
    public static void PreviewSceneProps(string path, IReadOnlyDictionary<string, JsonElement> values, string? place = null)
    {
        lock (_sceneHolds)
            if (_sceneHolds.TryGetValue(FullPath(path), out var h))
            {
                if (!h.Dragged.TryGetValue(place ?? "", out var d)) h.Dragged[place ?? ""] = d = new(StringComparer.Ordinal);
                foreach (var (name, v) in values) d[name] = v;
            }
        QueueSet("preview:scene_props:" + PlaceKey(path, place) + ":" + string.Join(",", values.Keys.Order(StringComparer.Ordinal)), () =>
            ResolveNow(new Req { Items = [path], OnlyItems = true, Place = place, Props = ScenePropsOnly, ItemSceneProps = values }));
    }

    // Every setting the resolver owns, live, from the settings as they are now — /settings, the volume key
    // on the global, normalization, a loudness measurement landing.
    // A rotation's next B gets the same values: the program's `defaults` (and every item's own, e.g. a loudness landed).
    public static void ApplyEffective()
    {
        QueueSet("resolve", () => ResolveNow(new Req { Fresh = true }));
        LiascapePlayerProgram.PushDefaults();
        LiascapePlayerProgram.PushItems();
    }

    // `path`'s own volume/speed (its override ?? the global) onto its source(s) — wherever they are (on
    // screen, either side of an effect, a pending B). Coalescible per item: it re-reads the override.
    // Batched (`override`, one pending pass for every item whose override changed — a loop over the whole
    // library is one command, not one per item).
    public static void ApplyOverride(string path)
    {
        QueueBatch("override", FullPath(path), paths => ResolveNow(new Req { Items = paths, OnlyItems = true, Props = PerItem }));
        LiascapePlayerProgram.PushItem(path); // a rotation's next B of it
    }

    // /preview (drag twin, no persist), literal values → the source(s) of `paths` — the item(s) the modal
    // edits, wherever they are: on screen, the outgoing A or incoming B of an effect, a pending B. No
    // paths → the playing item (`cur:*`, which mid-transition is the incoming side — so a drag on A must
    // name its paths, or it lands on B and stays there, since the persist that follows targets A by path).
    // Coalescible per edited selection + property: a drag's newest value replaces a still-pending one.
    // `place`: a wallpaper set per screen, on that place's sources alone.
    public static void Preview(int? volume, double? speed, IReadOnlyCollection<string>? paths = null, string? place = null)
    {
        bool playing = paths is not { Count: > 0 };
        string who = playing ? "<playing>" // resolved when it runs (a switch in between is a barrier)
            : string.Join("\n", paths!.Select(FullPath).Order(StringComparer.Ordinal)) + (place == null ? "" : "\u001f" + place);
        if (volume is int v)
            QueueSet("preview:gain.user:" + who, () => ResolveNow(new Req
            { Items = paths, PlayingItem = playing, OnlyItems = true, Place = place, Props = GainUser, ItemGainDb = MpvPropertyMap.VolumeDb(v) }));
        if (speed is double sp)
            QueueSet("preview:speed:" + who, () => ResolveNow(new Req
            { Items = paths, PlayingItem = playing, OnlyItems = true, Place = place, Props = SpeedOnly, ItemSpeed = sp }));
    }

    // The Settings page's global Volume/Speed drag (`/preview {global:true}`): the dragged value is the
    // transient GLOBAL — each live source whose item has no override for that field takes it, an
    // overridden one keeps its own (override ?? global). Only the dragged prop (a volume drag keeps
    // a speed the previous drag left). Coalescible per property; no `state` read while the map is cached,
    // no settings write (the UI's debounced /settings persists).
    public static void PreviewGlobal(int? volume, double? speed)
    {
        if (volume is int v) QueueSet("preview-global:gain.user", () => ResolveNow(new Req { Props = GainUser, GlobalGainDb = MpvPropertyMap.VolumeDb(v) }));
        if (speed is double sp) QueueSet("preview-global:speed", () => ResolveNow(new Req { Props = SpeedOnly, GlobalSpeed = sp }));
    }

    // A screen's own Volume/Speed drag (`/preview {screen}`): the dragged value is that screen's transient — its sources
    // whose item has no value of its own take it; nothing else moves, nothing is saved.
    public static void PreviewScreen(string id, int? volume, double? speed)
    {
        if (volume is int v) QueueSet($"preview-screen:gain.user:{id}", () => ResolveNow(new Req { Props = GainUser, ScreenId = id, ScreenGainDb = MpvPropertyMap.VolumeDb(v) }));
        if (speed is double sp) QueueSet($"preview-screen:speed:{id}", () => ResolveNow(new Req { Props = SpeedOnly, ScreenId = id, ScreenSpeed = sp }));
    }

    // ---- the screen level ---------------------------------------------------------------------------------------
    // A source's screen: the own screen whose values it takes (null: All's, the globals) and its `gain.screen` (−96 for a
    // muted screen). Guard: player-selftest ScreenLevelAssertions, adapter IT § "screens: per-screen settings live"
    // `Place`: whose values a wallpaper set per screen takes (LibMeta.At): that screen's id, "all" for every other source.
    internal sealed record Lvl(ScreenSetup? Level, double GainScreen, string Place = "all");

    // the screens connected now, in the carousel's order, each with the connector it is on
    private static List<ScreenSetup> ConnectedScreens(ScreensFile f, IReadOnlyDictionary<string, string> connected)
    {
        var on = ScreenIdentity.InOrder(f.Screens.Where(x => connected.ContainsKey(x.Id)));
        foreach (var x in on) x.Connector = connected[x.Id];
        return on;
    }

    // what a new source of `target` ("all" or a screen's id) plays with
    internal static Lvl LevelFor(string target)
    {
        var connected = LiascapePlayerScreens.Connected;
        if (connected.Count == 0) return new Lvl(null, 0, target);
        var f = ScreensService.Load();
        var on = ConnectedScreens(f, connected);
        var level = target == "all" ? null : on.FirstOrDefault(x => x.Id == target && !x.Follow);
        return new Lvl(level, ScreenRules.ScreenGainDb(level), target);
    }

    // Every main layer's fit (LiascapePlayerScreens.Fits: All's on a part of one picture, else its screen's, else
    // VideoScale): one `lay:*` set while they are all the same, else one per connected screen
    internal static void AssertFits(LiascapePlayerClient client, AppSettings s) => SetFits(client, s, LiascapePlayerScreens.Fits(Fit(s)), null);

    // `only`: the outputs that need one (null = every)
    private static void SetFits(LiascapePlayerClient client, AppSettings s, Dictionary<string, string?> fits, IReadOnlyCollection<string>? only)
    {
        if (fits.Values.Distinct().Count() <= 1)
        {
            // null: every one waits for a switch that changes its part
            if ((fits.Count == 0 ? Fit(s) : fits.Values.First()) is { } all)
                client.TryCall("set", new Dictionary<string, object?> { ["path"] = "lay:*:main.fit", ["value"] = all }, LiascapePlayerClient.QuickMs);
            return;
        }
        foreach (var x in (only ?? fits.Keys).Select(c => (Key: c, Fit: fits.TryGetValue(c, out var own) ? own : Fit(s))))
            if (x.Fit is { } fit)
                client.TryCall("set", new Dictionary<string, object?> { ["path"] = $"lay:{x.Key}:main.fit", ["value"] = fit }, LiascapePlayerClient.QuickMs);
    }

    private static readonly IReadOnlySet<string> ScreenLevelProps = new HashSet<string> { "gain.user", "speed", "fps_cap", "gain.screen" };
    // what a wallpaper set per screen can have another value of on each (its loudness follows its scene properties)
    private static readonly IReadOnlySet<string> PlaceProps = new HashSet<string> { "gain.user", "speed", "scene_props", "loudness_key", "gain.normalize", "loudness_lufs" };

    // The coalescing key of a per-item command on `path` (same file → same key, like SamePath).
    public static string FullPath(string path)
    {
        try { return Path.GetFullPath(path); } catch { return path; }
    }

    // ONE source's desired values (`r` = the pass's request, null for a new source; `item` = the source
    // belongs to one of the request's items, so their transient values apply). Only the request's props,
    // and only what they need (`settings` is loaded once, on first use): a drag preview reads neither the
    // settings nor the index, nor kicks a loudness measure.
    // `path` null = no item: the globals' values (a program's `defaults` — DesiredGlobal), never an item's own.
    // A source's volume and speed: the first of the chain that is set — the item's transient (a drag), its own value, its
    // screen's transient, its screen's own value, the global transient, the global. Nothing multiplies.
    // Guard: player-selftest ScreenLevelAssertions
    internal static double GainUserOf(double? itemDrag, int? itemOwn, double? screenDrag, int? screenOwn, double? globalDrag, Func<int> global) =>
        itemDrag ?? (itemOwn is int o ? MpvPropertyMap.VolumeDb(o) : (double?)null) ?? screenDrag
        ?? (screenOwn is int so ? MpvPropertyMap.VolumeDb(so) : (double?)null) ?? globalDrag ?? MpvPropertyMap.VolumeDb(global());

    internal static double SpeedOf(double? itemDrag, double? itemOwn, double? screenDrag, double? screenOwn, double? globalDrag, Func<double> global) =>
        Math.Clamp(itemDrag ?? itemOwn ?? screenDrag ?? screenOwn ?? globalDrag ?? global(), 0.1, 4.0);

    // the globals' values with a screen level (self-test)
    internal static Dictionary<string, object> DesiredWith(AppSettings s, Lvl lv) => Desired(null, () => s, false, null, item: false, lv);

    // `lv`: the source's screen level (null = none known: the globals, and no `gain.screen`).
    private static Dictionary<string, object> Desired(string? path, Func<AppSettings> settings, bool muted, Req? r, bool item, Lvl? lv = null)
    {
        var level = lv?.Level;
        bool screenDrag = level != null && r?.ScreenId == level.Id; // a drag of this source's screen's own value
        var props = r?.Props;
        bool Want(string p) => props == null || props.Contains(p);
        bool scene = path != null && PlayerHelper.IsScenePath(path);
        LibMeta? meta = null; bool metaRead = path == null;
        LibMeta? Meta() { if (!metaRead) { meta = LibraryStore.GetMeta(path!)?.At(lv?.Place ?? "all"); metaRead = true; } return meta; }
        // a scene whose sound waits for its plan: a new source starts on its loudness, and its sounds' options, from before
        // (ResolveNow keeps a live one's)
        var hold = scene ? HoldOf(path!) : null;
        LibMeta? SceneMeta() => r == null && hold != null ? hold.Was?.At(lv?.Place ?? "all") : Meta();
        var d = new Dictionary<string, object>();
        if (Want("gain.user"))
            d["gain.user"] = GainUserOf(item ? r!.ItemGainDb : null, Meta()?.Volume, screenDrag ? r!.ScreenGainDb : null, level?.Volume,
                r?.GlobalGainDb, () => settings().Volume);
        if (Want("speed"))
            d["speed"] = SpeedOf(item ? r!.ItemSpeed : null, Meta()?.Speed, screenDrag ? r!.ScreenSpeed : null, level?.Speed,
                r?.GlobalSpeed, () => settings().Speed);
        if (Want("af")) d["af"] = (path != null ? NormalizeAf(path, settings()) : null) ?? "";
        if (Want("no_audio")) d["no_audio"] = settings().NoAudio;
        if (Want("hwdec")) d["hwdec"] = HwDec(settings());
        if (Want("fps_cap")) d["fps_cap"] = (double)Math.Max(0, level?.FpsCap ?? settings().VideoFpsCap);
        if (Want("cache")) d["cache"] = !settings().DisableCache;
        if (Want("demuxer_max_mib")) d["demuxer_max_mib"] = (double)Math.Max(0, settings().DemuxerMaxMib);
        if (Want("demuxer_back_mib")) d["demuxer_back_mib"] = (double)Math.Max(0, settings().DemuxerMaxBackMib);
        if (Want("gain.mute")) d["gain.mute"] = muted ? MpvPropertyMap.SilentDb : 0.0;
        // a new source carries it only when it isn't the slot's own 0 (unity); a pass sends it back to 0 too
        if (Want("gain.screen") && lv != null && (r != null || lv.GainScreen != 0)) d["gain.screen"] = lv.GainScreen;
        // a scene's user properties: its overrides (+ a drag's transient values) — defaults aren't sent, LWE
        // loads them itself; `WithResets` adds the default of one the source still runs from an earlier override
        if (Want("scene_props") && scene)
        {
            Dictionary<string, JsonElement>? dragged = item && r!.ItemSceneProps != null ? new(r.ItemSceneProps, StringComparer.Ordinal) : null;
            if (r != null && (r.Ended ?? hold) is { } held)
                lock (_sceneHolds) foreach (var (name, v) in held.DraggedAt(lv?.Place)) (dragged ??= new(StringComparer.Ordinal)).TryAdd(name, v);
            object map = JsonSerializer.SerializeToElement(SceneProperties.PlayerMap(path!, Meta()?.SceneProps, dragged));
            if (r == null && hold != null)
                map = HeldProps(map, JsonSerializer.SerializeToElement(SceneProperties.PlayerMap(path!, SceneMeta()?.SceneProps)), hold.Sound, new HashSet<string>());
            d["scene_props"] = map;
        }
        // ordered after scene_props: the scene's audio configuration (the estimator's fingerprint of its props; "" =
        // never estimated) — the player keeps one measurement per (path, key); a change sends the new configuration's
        // seed right after it (ResolveNow)
        if (Want("loudness_key") && scene && C.Capabilities.Contains("scene_loudness_key"))
            d["loudness_key"] = SceneMeta()?.SceneLoudnessFp ?? "";
        // a scene's loudness normalization: its current configuration's loudness (live, else estimated) → a plain
        // gain (0 until known / when off)
        if (Want("gain.normalize") && scene) d["gain.normalize"] = SceneNormalizeDb(SceneMeta(), settings());
        if (Want("loudness_lufs")) d["loudness_lufs"] = LoudnessLufs(path, SceneMeta(), settings());
        return d;
    }

    // `want` (an item's scene_props map) + the default of every property `have` (what the source runs) still
    // carries and `want` doesn't: the player keeps a removed key's value until the next open, so a reset sends
    // the default explicitly. A name no editable property of the scene has any more is dropped.
    private static object WithResets(string path, JsonElement want, object? have)
    {
        if (have is not JsonElement { ValueKind: JsonValueKind.Object } h) return want;
        Dictionary<string, object?>? merged = null;
        foreach (var p in h.EnumerateObject())
        {
            if (want.TryGetProperty(p.Name, out _)) continue;
            if (SceneProperties.PlayerDefault(path, p.Name) is not { } def) continue;
            merged ??= want.EnumerateObject().ToDictionary(x => x.Name, x => (object?)x.Value);
            merged[p.Name] = def;
        }
        return merged == null ? want : JsonSerializer.SerializeToElement(new SortedDictionary<string, object?>(merged, StringComparer.Ordinal));
    }

    private enum Sent { Ok, Gone, Failed, Stalled }

    // One pass (on the queue's worker — every pass and every map reader runs there). Returns how many
    // sources it covered (0 = none of the request's items is live, or no answer).
    private static int ResolveNow(Req r)
    {
        var client = C;
        if (!client.SocketExists) return 0; // nothing plays → nothing to set (sources take settings at creation)
        var items = r.Items?.Select(FullPath).ToHashSet();
        for (int attempt = 0; attempt < 2; attempt++)
        {
            if ((r.Fresh ? ReadLive(client) : CachedLive(client)) is not { } live) return 0;
            if (r.Fresh) ForgetOpened(live.Values);
            if (r.Fresh) lock (_pinLock) foreach (var pins in new[] { _normPins, _loudPins })
                foreach (var gone in pins.Keys.Where(k => !live.Values.ContainsKey(k)).ToList()) pins.Remove(gone);
            AppSettings? loaded = null;
            AppSettings S() => loaded ??= SettingsService.Load(); // only when a value needs it (not a drag preview)
            bool muted = PlayerHelper.IsMuted;
            string? playing = r.PlayingItem && CurrentPath() is string cp ? FullPath(cp) : null; // null (no output shows one): no item
            // what plays is what All shows: set per screen, its sources elsewhere keep their own
            string? place = r.Place ?? (playing != null && LibraryStore.GetMeta(playing)?.Screens != null ? "all" : null);
            int covered = 0;
            bool stale = false;
            // the screen level of each source, from the outputs that show it (only when a pass wants a value it changes)
            bool screenProps = r.Props == null || r.Props.Overlaps(ScreenLevelProps) || r.Props.Overlaps(PlaceProps);
            var connected = LiascapePlayerScreens.Connected;
            ScreensFile? sf = screenProps && connected.Count > 0 ? ScreensService.Load() : null;
            var on = sf == null ? [] : ConnectedScreens(sf, connected);
            bool anyOwn = on.Any(x => !x.Follow);
            // null = leave the screen-level values alone: a source no output shows yet (a pending B, the parked one) while
            // screens have their own — its create props or its program's defaults already carry its screen's
            Lvl? LvlOf(string id)
            {
                if (sf == null) return null;
                if (!live.Connectors.TryGetValue(id, out var cs) || cs.Count == 0)
                    return anyOwn ? null : new Lvl(null, 0);
                var level = ScreenRules.LevelOf(cs, on);
                return new Lvl(level, ScreenRules.ScreenGainDb(level), level?.Id ?? "all");
            }
            foreach (var (path, ids) in live.Map)
            {
                bool item = (items?.Contains(path) ?? false) || (playing != null && path == playing);
                if (r.OnlyItems && !item) continue;
                covered += ids.Count;
                var hold = HoldOf(path);
                var wants = new Dictionary<string, Dictionary<string, object>>(StringComparer.Ordinal);
                bool? perScreen = null;
                foreach (var id in ids)
                {
                    var lv = LvlOf(id);
                    bool here = place == null || lv?.Place == place;
                    if (r.OnlyItems && !here) continue;
                    // a screen's own drag moves its sources only: another screen's drag in flight keeps its value
                    if (r.ScreenId != null && lv?.Level?.Id != r.ScreenId) continue;
                    bool untouched = lv == null && sf != null;
                    var wkey = $"{lv?.Level?.Id}|{lv?.GainScreen}|{untouched}";
                    if (!wants.TryGetValue(wkey, out var want))
                    {
                        want = Desired(path, S, muted, r, item && here, lv);
                        if (untouched) foreach (var k in ScreenLevelProps) want.Remove(k);
                        // nor its values set per screen, while which screen it is on isn't known
                        if (lv == null && screenProps && (perScreen ??= LibraryStore.GetMeta(path)?.Screens != null) == true)
                            foreach (var k in PlaceProps) want.Remove(k);
                        wants[wkey] = want;
                    }
                    if (!live.Values.TryGetValue(id, out var have)) live.Values[id] = have = [];
                    bool keyChanged = false;
                    LibMeta? Running() => have.GetValueOrDefault("loudness_key") is string { Length: > 0 } key
                        && LibraryStore.GetMeta(path)?.InConfiguration(key) is { } m ? m : hold?.Was?.At(lv?.Place ?? "all");
                    bool? before = null; // it has the file open that was at its path before this one
                    foreach (var (prop, wanted) in want)
                    {
                        if (hold != null && prop == "loudness_key") continue; // its plan's pass brings it
                        var v0 = wanted;
                        // held, it plays the configuration from before while the index may have the next one's loudness
                        if (hold != null && (prop is "gain.normalize" or "loudness_lufs"))
                            v0 = prop == "gain.normalize" ? SceneNormalizeDb(Running(), S()) : LoudnessLufs(path, Running(), S());
                        if (prop is "af" or "loudness_lufs" && !PlayerHelper.IsScenePath(path) && (before ??= OpenedBefore(client, id, path)) == true)
                            v0 = OfOpened(id, path, prop, have.GetValueOrDefault(prop), v0, S());
                        var v = prop == "scene_props" && v0 is JsonElement sp ? WithResets(path, sp, have.GetValueOrDefault(prop)) : v0;
                        if (hold != null && prop == "scene_props")
                        {
                            HashSet<string> dragged = item && here && r.ItemSceneProps != null ? [.. r.ItemSceneProps.Keys] : [];
                            lock (_sceneHolds) dragged.UnionWith(hold.DraggedAt(lv?.Place).Select(x => x.Key));
                            v = HeldProps(v, have.GetValueOrDefault(prop), hold.Sound, dragged);
                        }
                        if (prop == "gain.normalize" && v0 is double indexDb)
                            lock (_pinLock)
                            {
                                // the play keeps its normalization (NormalizePin above)
                                _normPins.TryGetValue(id, out var pin);
                                double? running = have.GetValueOrDefault(prop) is double hd ? hd : null;
                                bool repin = (r.RepinNormalize && item && (r.RepinKey is not { Length: > 0 } || have.GetValueOrDefault("loudness_key") is not string lk || lk == r.RepinKey)) || (r.RepinOnKeyChange && keyChanged);
                                var np = PinNormalize(pin, path, running, indexDb, S(), repin);
                                _normPins[id] = np;
                                v = np.Db;
                            }
                        // the play keeps the loudness it started with, as its normalization, so "Loudest" never moves to
                        // another screen for a measurement landing mid-song; a track found silent goes at once
                        if (prop == "loudness_lufs" && v0 is double lufs && lufs > SilentLufs)
                            lock (_pinLock)
                            {
                                _loudPins.TryGetValue(id, out var pin);
                                var np = PinNormalize(pin, path, have.GetValueOrDefault(prop) as double?, lufs, S(), repin: false);
                                _loudPins[id] = np;
                                v = np.Db;
                            }
                        // a gain slot the state doesn't list runs at its unity 0
                        object? h = have.TryGetValue(prop, out var hv) ? hv : prop == "gain.screen" ? 0.0 : null;
                        if (!r.Force && h != null && Same(h, v)) continue;
                        var sent = Send(client, id, prop, v);
                        if (sent == Sent.Ok) have[prop] = v;
                        // a new audio configuration: the source continues THAT configuration's measurement — its live
                        // state, else its estimate's 10 s seed ({} = nothing: the player's book may still hold some)
                        if (sent == Sent.Ok && prop == "loudness_key")
                        {
                            keyChanged = true;
                            object seed = LibraryService.SceneLoudnessSeed(path, lv?.Place ?? "all") is JsonElement sd ? sd : new Dictionary<string, object>();
                            if (Send(client, id, "loudness_seed", seed) == Sent.Ok) have["loudness_seed"] = seed;
                        }
                        else if (sent == Sent.Stalled) return covered; // the rest would fail fast too; the reapply catches up
                        else if (sent == Sent.Gone) { stale = true; break; } // retired meanwhile: its other props too
                    }
                }
            }
            // each main layer's fit (AssertFits)
            if (r.Fresh && (r.Props == null || r.Props.Contains("fit")))
            {
                var fits = LiascapePlayerScreens.Fits(Fit(S()));
                var wrong = live.LayerFit.Where(kv => (fits.TryGetValue(kv.Key, out var want) ? want : Fit(S())) is { } fit && fit != kv.Value).Select(kv => kv.Key).ToList();
                if (wrong.Count > 0) SetFits(client, S(), fits, wrong);
            }
            if (!stale) return covered;
            InvalidateSources(); // a source went (a switch meanwhile): new ones may have come — once more, re-read
        }
        return 0;
    }

    // `set <id>.<prop>` (gain.mute, gain.screen: `animate` over 30 ms — never a step). item 6: QuickMs, never the
    // 2000 ms default — a queued property set.
    private static Sent Send(LiascapePlayerClient client, string id, string prop, object v)
    {
        try
        {
            if (prop is "gain.mute" or "gain.screen")
                client.Call("animate", new Dictionary<string, object?> { ["path"] = $"{id}.{prop}", ["to"] = v, ["duration_ms"] = 30 }, LiascapePlayerClient.QuickMs);
            else if (prop == "gain.normalize")
                client.Call("animate", new Dictionary<string, object?> { ["path"] = $"{id}.{prop}", ["to"] = v, ["duration_ms"] = NormalizeRampMs }, LiascapePlayerClient.QuickMs);
            else
                client.Call("set", new Dictionary<string, object?> { ["path"] = $"{id}.{prop}", ["value"] = v }, LiascapePlayerClient.QuickMs);
            return Sent.Ok;
        }
        catch (LiascapePlayerException e) when (e.Code == "no_such_node") { return Sent.Gone; }
        catch (LiascapePlayerException e) when (e.Code is "timeout" or "io")
        {
            LiascapePlayerClient.Log($"set {id}.{prop} failed — {e} (rest of this pass skipped; R81 re-applies)");
            return Sent.Stalled;
        }
        catch (LiascapePlayerException e) { LiascapePlayerClient.Log($"set {id}.{prop}={v} failed — {e}"); return Sent.Failed; }
    }

    private static bool Same(object? have, object want) => (have, want) switch
    {
        (JsonElement a, JsonElement b) => JsonSame(a, b),
        (double a, double b) => Math.Abs(a - b) <= 1e-4,
        (null, _) => false,
        _ => have.Equals(want),
    };

    // Two JSON values alike (a Map prop: what the player reports vs what we'd send) — numbers within 1e-6
    // (the player's f64s round-trip, a C# double prints differently from serde's), objects by key set.
    internal static bool JsonSame(JsonElement a, JsonElement b)
    {
        if (a.ValueKind == JsonValueKind.Number && b.ValueKind == JsonValueKind.Number) return Math.Abs(a.GetDouble() - b.GetDouble()) <= 1e-6;
        if (a.ValueKind != b.ValueKind) return false;
        switch (a.ValueKind)
        {
            case JsonValueKind.Object:
                var ap = a.EnumerateObject().ToList();
                if (ap.Count != b.EnumerateObject().Count()) return false;
                foreach (var p in ap) if (!b.TryGetProperty(p.Name, out var bv) || !JsonSame(p.Value, bv)) return false;
                return true;
            case JsonValueKind.Array:
                if (a.GetArrayLength() != b.GetArrayLength()) return false;
                return a.EnumerateArray().Zip(b.EnumerateArray()).All(z => JsonSame(z.First, z.Second));
            case JsonValueKind.String: return a.GetString() == b.GetString();
            default: return true; // true/false/null: same kind = same value
        }
    }

    // A property OUTSIDE the resolver: a layer prop → `lay:*:main`; mpv's `pause` → the player-level
    // pause (never a node's own `paused`); anything else (`loop`, a decode/buffer literal no path
    // sends) → `srcs:*` (on-screen sources + an in-flight transition's pending B).
    // QuickMs — a queued property set, never the 2000 ms default.
    private static List<string> Set(string prop, object value)
    {
        var client = C;
        if (!client.SocketExists) return []; // nothing plays → nothing to set (sources take settings at creation)
        string path = prop is "fit" or "viewport" or "opacity" ? $"lay:*:main.{prop}"
            : prop == "player.paused" ? "player.paused"
            : $"srcs:*.{prop}";
        try { return Targets(client.Call("set", new Dictionary<string, object?> { ["path"] = path, ["value"] = value }, LiascapePlayerClient.QuickMs)); }
        catch (LiascapePlayerException e) { LiascapePlayerClient.Log($"set {prop}={value} failed — {e}"); return []; }
    }

    // The mpv IPC args PlayerHelper.SendCommand/TrySendCommand still build. Property sets go through
    // MpvPropertyMap: a volume/speed literal (`/volume {value}`) is the PLAYING item's transient value in
    // a resolver pass (every other source keeps its own — never a `srcs:*` broadcast); a mute change is a
    // forced resolver pass from PlayerHelper.IsMuted (SetMute / SetUserMute send exactly that); anything
    // else → `Set`. mpv-playlist plumbing (loadfile/playlist-*/loop-file/
    // loop-playlist) has no liascape-player meaning — liascape's timed machinery owns rotation and the
    // transition recipe owns A's loop — so it's acknowledged and dropped.
    public static bool Mpv(object[] args)
    {
        if (args.Length == 0) return false;
        var cmd = args[0] as string ?? args[0]?.ToString() ?? "";
        var name = args.Length > 1 ? args[1] as string ?? args[1]?.ToString() ?? "" : "";
        switch (cmd)
        {
            case "loadfile" or "playlist-clear" or "playlist-next" or "playlist-prev" or "playlist-shuffle" or "playlist-unshuffle":
                return true;
            case "set" or "set_property" when name is "loop-file" or "loop-playlist":
                return true;
        }
        if (MpvPropertyMap.Translate(args) is not { } t) return false;
        // ordered, never on the caller's thread (it may hold PlayerHelper's _lock); the newest value of a
        // property wins over a still-pending one
        Action run = t.prop switch
        {
            "gain.user" => () => ResolveNow(new Req { PlayingItem = true, Props = GainUser, ItemGainDb = (double)t.value }),
            "speed" => () => ResolveNow(new Req { PlayingItem = true, Props = SpeedOnly, ItemSpeed = (double)t.value }),
            "gain.mute" => () => ResolveNow(new Req { Props = MuteOnly, Force = true }),
            _ => () => Set(t.prop, t.value),
        };
        QueueSet("set:" + t.prop, run);
        if (t.prop == "gain.mute") LiascapePlayerProgram.PushDefaults(); // a rotation's next B starts muted / unmuted too
        return true;
    }

    // Player-level pause. The Player node's `paused` (docs/player/modules/graph-properties.md § Player-level pause) freezes every source's EFFECTIVE pause (`node.paused || player.paused`,
    // never the node's own raw value, so a recipe-held side like reveal/frozen's A stays exactly as the
    // recipe left it) AND the transition recipe's own clock (`Runtime::now()` excises paused time), so
    // one `set player.paused` now freezes a pending B and an in-flight effect too — the interim R75a
    // `srcs:*.paused` ruling (write every source directly, nothing recipe-aware) is gone.
    // I3: no copy of the pause state lives here — `get player.paused` is the truth (it survives
    // a player restart via its snapshot, and a toggle from any process).
    // `said`: the new value, once the player took it; a toggle it didn't take says nothing.
    public static bool TogglePause(Action<bool>? said = null)
    {
        var client = C;
        if (!client.SocketExists) return false;
        if (PlayerPaused(client) is not bool paused) return false;
        bool now = !paused;
        if (client.TryCall("set", new Dictionary<string, object?> { ["path"] = "player.paused", ["value"] = now }, LiascapePlayerClient.QuickMs) == null) return false;
        said?.Invoke(now);
        return true;
    }

    // A toggle reads the state, so it is never coalesced. `said` runs on the queue's worker: toggles say their values in the
    // order the player took them, however long the queue made them wait.
    public static void QueuePauseToggle(Action<bool> said) => QueueEssential(() => { TogglePause(said); });

    // `get player.paused` (null = no player / no answer). Synchronous but quick (QuickMs).
    public static bool IsPlayerPaused() => C is { SocketExists: true } client && PlayerPaused(client) == true;

    private static bool? PlayerPaused(LiascapePlayerClient client)
    {
        try
        {
            var v = client.Call("get", new Dictionary<string, object?> { ["path"] = "player.paused" }, LiascapePlayerClient.QuickMs).GetProperty("value");
            return v.ValueKind switch { JsonValueKind.True => true, JsonValueKind.False => false, _ => null };
        }
        catch (LiascapePlayerException) { return null; }
    }

    // I1 (final review): a NEW wallpaper session (Apply, a restore's replay) starts playing — a pause belongs to
    // the session it was made in. Queued (callers hold PlayerHelper's _lock), ahead of the session's switch.
    // (`stop` clears the player's pause on its own.)
    public static void QueueNewSession() => QueueEssential(() =>
    {
        var client = C;
        if (client.SocketExists)
            client.TryCall("set", new Dictionary<string, object?> { ["path"] = "player.paused", ["value"] = false }, LiascapePlayerClient.QuickMs);
    });

    // ---- queries -----------------------------------------------------------------------------------
    // anything on any screen (All's or a screen's own)
    public static bool IsPlaying() => GetCur("path") is JsonElement { ValueKind: JsonValueKind.String } v && v.GetString() is { Length: > 0 };

    // `restore`: anything on a target's screens, coming or parked (no output: what the next one shows) — a restored
    // snapshot's content. "all" while no screen has its own wallpaper = every output. null = no answer.
    public static bool? ShowsAnything(string target = "all")
    {
        var client = C;
        if (!client.SocketExists) return false;
        IReadOnlyList<string>? conns = null;
        if (target != "all" || LiascapePlayerScreens.OwnTargets().Count > 0)
        {
            conns = LiascapePlayerScreens.ConnectorsOf(target);
            if (conns.Count == 0) return target == "all"; // every screen has its own: nothing of All's to replay
        }
        return ShownOrIncoming(client, parked: target == "all", conns) is { } shown ? shown.Count > 0 : null;
    }

    // What a target shows: All's (every screen while none has its own wallpaper, else the first one following All) or a
    // screen's own; null = nothing (or no answer).
    public static string? CurrentPath(string target = "all") => CurrentPath(target, out _);

    // `answered` false = the player didn't answer (a timeout or the stall breaker): null then means "not known", not
    // "nothing shows". All's answer is remembered for CurrentPathOrLast.
    private static string? CurrentPath(string target, out bool answered)
    {
        if (_cutting.TryGetValue(target, out var cut) && Environment.TickCount64 - cut.At < CutMs) { answered = true; return cut.B; }
        var path = CurOf(target, "path", out answered) is JsonElement { ValueKind: JsonValueKind.String } v && v.GetString() is { Length: > 0 } s ? s : null;
        if (answered && target == "all") _lastCur = path;
        return path;
    }

    // A cut that started, by target: the player swaps the picture once A's sound has faded out (30 ms), and `cur:` names A until
    // then. Every page was told B at the start; an answer or a screens-changed that still said A would put it back, with no
    // event to correct it. Over at the cut's outcome (CutMs: an outcome lost in a reconnect).
    // Guards: player-selftest ScreenLayoutAssertions, CutWindowAssertions, probe-screens screens:status:loopEnds
    private const int CutMs = 1000;
    private static readonly ConcurrentDictionary<string, (string Corr, string B, long At)> _cutting = new();

    // `cur:<output>.<prop>` of a target's first output that shows something; All's while no screen has its own = `cur:*` (GetCur)
    private static JsonElement? CurOf(string target, string prop, out bool answered)
    {
        if (target == "all" && LiascapePlayerScreens.OwnTargets().Count == 0) return GetCur(prop, out answered);
        answered = true;
        var conns = LiascapePlayerScreens.ConnectorsOf(target);
        var client = C;
        return client.SocketExists ? FirstCur(client, conns, prop, out answered) : null;
    }

    // `cur:<c>.<prop>` of the first of `conns` that shows something: one out of use has no `cur:` while the next ones play.
    // Guard: adapter IT § "screens: what plays across replugs, restarts and screens out of use" (VIRTUAL-1 out of use)
    private static JsonElement? FirstCur(LiascapePlayerClient client, IReadOnlyList<string> conns, string prop, out bool answered)
    {
        answered = true;
        foreach (var c in conns)
            try { return client.Call("get", new Dictionary<string, object?> { ["path"] = $"cur:{c}.{prop}" }, LiascapePlayerClient.QuickMs).GetProperty("value"); }
            catch (LiascapePlayerException e) when (e.Code == "no_such_node") { } // nothing shown there
            catch (LiascapePlayerException e) { answered = e.Code != "timeout"; return null; }
        return null;
    }

    // What `/current` names: the player's answer, or while it doesn't answer, the last path it reported (a query's answer,
    // a `transition.started`'s B, our own stop). A page takes a "nothing plays" there as the truth: loaded during a stall,
    // it would unmark the playing item until the next switch (no event follows). Guard: matrix load:duringStall
    public static string? CurrentPathOrLast(string target = "all") =>
        CurrentPath(target, out bool answered) is string p ? p : answered || target != "all" ? null : _lastCur;
    private static volatile string? _lastCur;

    // What each target shows: "all" (while a screen follows it) and every screen with its own wallpaper.
    public static Dictionary<string, string?> ShownByTarget()
    {
        var own = LiascapePlayerScreens.OwnTargets();
        var shown = new Dictionary<string, string?>(StringComparer.Ordinal);
        if (own.Count == 0 || LiascapePlayerScreens.ConnectorsOf("all").Count > 0) shown["all"] = CurrentPathOrLast();
        foreach (var id in own) shown[id] = CurrentPath(id);
        return shown;
    }

    public static double? Query(string prop) =>
        GetCur(prop) is JsonElement { ValueKind: JsonValueKind.Number } v ? v.GetDouble() : null;

    // `get cur:*.<prop>` (deduplicated across outputs); with different sources per output → the first
    // output's that shows something. Never spawns; null when nothing is on screen / no player.
    private static JsonElement? GetCur(string prop) => GetCur(prop, out _);

    // `answered` false only for a request the player never answered (code "timeout": no reply, the stall breaker, a busy
    // connection); no_such_node (nothing shown) and io (no player) are answers
    private static JsonElement? GetCur(string prop, out bool answered)
    {
        answered = true;
        var client = C;
        if (!client.SocketExists) return null;
        const int q = LiascapePlayerClient.QuickMs;
        try { return client.Call("get", new Dictionary<string, object?> { ["path"] = $"cur:*.{prop}" }, q).GetProperty("value"); }
        catch (LiascapePlayerException e) when (e.Code == "ambiguous")
        {
            try
            {
                var st = client.Call("state", null, q);
                return FirstCur(client, st.GetProperty("outputs").EnumerateArray().Select(o => Str(o, "name")).Where(n => n.Length > 0).ToList(), prop, out answered);
            }
            catch (LiascapePlayerException e2) { answered = e2.Code != "timeout"; return null; }
        }
        catch (LiascapePlayerException e) { answered = e.Code != "timeout"; return null; } // no_such_node = nothing shown; io = no player
    }

    private static JsonElement? Graph(LiascapePlayerClient client)
    {
        if (!client.SocketExists) return null;
        try { return client.Call("state", null, LiascapePlayerClient.QuickMs).GetProperty("graph"); } // item 6
        catch (LiascapePlayerException e) { LiascapePlayerClient.Log($"state failed — {e}"); return null; }
    }

    // Paths on screen now or about to be: every layer's content (an effect's incoming side, never its
    // outgoing one — that is leaving anyway) plus the B of every requested switch that isn't an aligned
    // one still waiting for A's end (the rotation retargets those). `cur:*` alone misses a switch that
    // was requested but isn't running yet (trashing an item right after applying it kept it playing),
    // and the parked wallpaper (no output: what the next one shows).
    // A still-queued switch is waited for (bounded) so it counts too.
    // Guard: scripts/test-liascape-player-adapter.sh § I4 ("trash of the parked wallpaper")
    public static List<string> ShownOrIncomingPaths()
    {
        var client = C;
        if (!client.SocketExists) return [];
        try { Drain().Wait(1000); } catch { }
        return ShownOrIncoming(client, parked: true) ?? [];
    }

    // One `state` read (no drain — ReconcileShown runs ON the queue's worker): every layer's content (an
    // effect's `to`) or the restored source it waits for (`outputs[].pending`), each requested switch's B
    // unless it's an aligned one waiting for A's end, and with
    // `parked` the parked wallpaper (no output: what the next one shows). null = no answer.
    private static List<string>? ShownOrIncoming(LiascapePlayerClient client, bool parked, IReadOnlyCollection<string>? connectors = null)
    {
        // `connectors`: only what those outputs show or are switching to (a target's outputs); null = every output
        bool Mine(string conn) => connectors == null || connectors.Contains(conn);
        var paths = new List<string>();
        JsonElement st;
        try { st = client.Call("state", null, LiascapePlayerClient.QuickMs); }
        catch (LiascapePlayerException e) { LiascapePlayerClient.Log($"state failed — {e}"); return null; }
        if (!st.TryGetProperty("graph", out var g) || g.ValueKind != JsonValueKind.Object) return paths;
        string? PathOf(string id) =>
            id.Length > 0 && g.TryGetProperty(id, out var n) && Str(n, "kind") is not ("effect" or "layer") && Str(n, "path") is { Length: > 0 } p ? p : null;
        void Add(string? p) { if (p != null && !paths.Contains(p)) paths.Add(p); }
        foreach (var n in g.EnumerateObject())
        {
            if (Str(n.Value, "kind") != "layer") continue;
            if (connectors != null && !(n.Name.StartsWith("lay:", StringComparison.Ordinal) && n.Name.EndsWith(":main", StringComparison.Ordinal)
                                        && Mine(n.Name[4..^5]))) continue;
            var content = Str(n.Value, "content");
            Add(g.TryGetProperty(content, out var c) && Str(c, "kind") == "effect" ? PathOf(Str(c, "to")) : PathOf(content));
        }
        if (st.TryGetProperty("transitions", out var trs) && trs.ValueKind == JsonValueKind.Array)
            foreach (var t in trs.EnumerateArray())
                if (Str(t, "phase") is not ("waiting_start" or "done") && (connectors == null || OutputsOfTransition(t).Any(Mine)))
                    Add(PathOf(Str(t, "to")));
        // A restored wallpaper whose layer waits for its source's first frame shows it then: it counts as
        // shown, or a `restore` during the wait would replay LastSession over it.
        if (st.TryGetProperty("outputs", out var outs) && outs.ValueKind == JsonValueKind.Array)
            foreach (var o in outs.EnumerateArray())
                if (Mine(Str(o, "name")) && o.TryGetProperty("pending", out var pd) && pd.ValueKind == JsonValueKind.String) Add(PathOf(pd.GetString()!));
        if (parked && st.TryGetProperty("parked", out var pk) && pk.ValueKind == JsonValueKind.String) Add(PathOf(pk.GetString()!));
        return paths;
    }

    private static IEnumerable<string> OutputsOfTransition(JsonElement t) =>
        t.TryGetProperty("outputs", out var o) && o.ValueKind == JsonValueKind.Array
            ? o.EnumerateArray().Select(x => (x.GetString() ?? "") is var id && id.StartsWith("out:", StringComparison.Ordinal) ? id[4..] : id)
            : [];

    // What a target's outputs show or are switching to (after everything queued so far); null = no answer.
    public static List<string>? ShownOn(string target)
    {
        var client = C;
        if (!client.SocketExists) return [];
        try { Drain().Wait(1000); } catch { }
        var conns = LiascapePlayerScreens.ConnectorsOf(target);
        if (conns.Count == 0) return [];
        return ShownOrIncoming(client, parked: false, conns);
    }

    // ---- the live sources, cached (speed storm: a /preview cost `state` + the `set`s every time) -----
    // One `state` read → `Live`: full item path → source ids for every live media source (no
    // snapshot/colour), what each source runs (its graph values, `gain.<slot>` flattened), and every main
    // layer's `fit`. A source's id and path never change while it lives, and the player never reuses an
    // id (`src<N>`, monotonic per process), so the map changes only when sources come or go: a switch
    // (ours or another client's — `transition.scheduled` creates the B), a handoff (A goes), a
    // cancel/failure (B goes), a stop, an output's sources retired, a new player process (Generation).
    // Every one of those invalidates it: our own Switch/Stop/cancel/upgrade synchronously (they run on the
    // queue's worker, like every reader), the player's own changes through the subscribed events
    // (LiascapePlayerClient.Topics), a restart through Generation + OnRestarted. It is only trusted while the
    // event connection is live (a reconnect gap loses events → `Subscribed` invalidates), a read while an
    // invalidation happened is never stored (epoch), and a pass that finds a cached id gone
    // (`no_such_node`) invalidates and re-reads once. The VALUES are the resolver's diff for a cached pass
    // (a preview): the read's, then every value a pass `set` since (only on success). So a drag costs one
    // `set` per source; a Fresh pass reads `state` again anyway and refreshes the whole cache.
    private sealed class Live
    {
        public Dictionary<string, List<string>> Map { get; } = new();                  // full path → ids
        public Dictionary<string, Dictionary<string, object?>> Values { get; } = new(); // id → prop → value
        public Dictionary<string, string> LayerFit { get; } = new();                    // connector → its main layer's fit
        // id → the outputs that show it or switch to it (a layer, either side of its effect, a transition's B, a layer
        // waiting for it): the screen level's input
        public Dictionary<string, List<string>> Connectors { get; } = new();
        public void On(string id, string connector)
        {
            if (id.Length == 0 || connector.Length == 0) return;
            if (!Connectors.TryGetValue(id, out var l)) Connectors[id] = l = [];
            if (!l.Contains(connector)) l.Add(connector);
        }
    }

    private static readonly object _srcLock = new();
    private static Live? _live;
    private static int _liveGen = -1;
    private static int _srcEpoch;
    private static int _srcMapReads;
    // `state` reads made to (re)build the map — self-test evidence of the cache
    public static int SourceMapReads => Volatile.Read(ref _srcMapReads);
    // bumped by every invalidation — self-test evidence that an event reached the map
    public static int SourceEpoch { get { lock (_srcLock) return _srcEpoch; } }

    public static void InvalidateSources()
    {
        lock (_srcLock) { _srcEpoch++; _live = null; }
    }

    // the cached live sources, else one `state` read
    private static Live? CachedLive(LiascapePlayerClient client)
    {
        client.StartEvents(); // idempotent; the map is cached only once events flow
        lock (_srcLock)
            if (_live != null && _liveGen == client.Generation && client.EventsLive) return _live;
        return ReadLive(client);
    }

    // one `state` read (null = no answer); stored as the cache unless something invalidated it meanwhile
    private static Live? ReadLive(LiascapePlayerClient client)
    {
        client.StartEvents();
        int epoch;
        lock (_srcLock) epoch = _srcEpoch;
        int gen = client.Generation;
        Interlocked.Increment(ref _srcMapReads);
        if (!client.SocketExists) return null;
        JsonElement st;
        try { st = client.Call("state", null, LiascapePlayerClient.QuickMs); }
        catch (LiascapePlayerException e) { LiascapePlayerClient.Log($"state failed — {e}"); return null; }
        if (!st.TryGetProperty("graph", out var g) || g.ValueKind != JsonValueKind.Object) return null;
        var live = new Live();
        foreach (var n in g.EnumerateObject())
        {
            var v = n.Value;
            if (n.Name.StartsWith("lay:", StringComparison.Ordinal) && n.Name.EndsWith(":main", StringComparison.Ordinal))
            {
                var conn = n.Name[4..^5];
                live.LayerFit[conn] = Str(v, "fit");
                var content = Str(v, "content");
                if (g.TryGetProperty(content, out var c) && Str(c, "kind") == "effect") { live.On(Str(c, "from"), conn); live.On(Str(c, "to"), conn); }
                else live.On(content, conn);
                continue;
            }
            if (!v.TryGetProperty("gain_effective_db", out _) || Str(v, "kind") is "snapshot" or "color") continue; // sources only
            var sp = Str(v, "path");
            if (sp.Length == 0) continue;
            var key = FullPath(sp);
            if (!live.Map.TryGetValue(key, out var l)) live.Map[key] = l = [];
            l.Add(n.Name);
            live.Values[n.Name] = ValuesOf(v);
        }
        if (st.TryGetProperty("transitions", out var trs) && trs.ValueKind == JsonValueKind.Array)
            foreach (var t in trs.EnumerateArray())
                foreach (var o in OutputsOfTransition(t)) live.On(Str(t, "to"), o);
        if (st.TryGetProperty("outputs", out var outs) && outs.ValueKind == JsonValueKind.Array)
            foreach (var o in outs.EnumerateArray())
            {
                if (o.TryGetProperty("pending", out var pd) && pd.ValueKind == JsonValueKind.String) live.On(pd.GetString()!, Str(o, "name"));
                // the wallpaper that comes back there if the switch on its way fails: with its screen's values
                if (o.TryGetProperty("standby", out var sb) && sb.ValueKind == JsonValueKind.String) live.On(sb.GetString()!, Str(o, "name"));
            }
        lock (_srcLock)
            if (epoch == _srcEpoch && gen == client.Generation && client.EventsLive) { _live = live; _liveGen = gen; }
        return live;
    }

    // a source node's graph values: numbers as double, strings, bools; `gain: {slot: dB}` → `gain.<slot>`
    private static Dictionary<string, object?> ValuesOf(JsonElement node)
    {
        var d = new Dictionary<string, object?>();
        foreach (var p in node.EnumerateObject())
        {
            if (p.Name == "gain" && p.Value.ValueKind == JsonValueKind.Object)
            {
                foreach (var slot in p.Value.EnumerateObject())
                    if (slot.Value.ValueKind == JsonValueKind.Number) d["gain." + slot.Name] = slot.Value.GetDouble();
                continue;
            }
            d[p.Name] = p.Value.ValueKind switch
            {
                JsonValueKind.Number => p.Value.GetDouble(),
                JsonValueKind.String => p.Value.GetString(),
                JsonValueKind.True => true,
                JsonValueKind.False => false,
                JsonValueKind.Object => p.Value.Clone(), // a Map prop (`scene_props`), diffed by JsonSame
                _ => null,
            };
        }
        return d;
    }

    private static bool SamePath(string? a, string? b)
    {
        if (string.IsNullOrEmpty(a) || string.IsNullOrEmpty(b)) return false;
        try { return Path.GetFullPath(a) == Path.GetFullPath(b); } catch { return a == b; }
    }

    private static List<string> Targets(JsonElement res) =>
        res.ValueKind == JsonValueKind.Object && res.TryGetProperty("targets", out var t) && t.ValueKind == JsonValueKind.Array
            ? t.EnumerateArray().Select(x => x.GetString() ?? "").Where(x => x.Length > 0).ToList()
            : [];

    private static string Str(JsonElement e, string name) =>
        e.ValueKind == JsonValueKind.Object && e.TryGetProperty(name, out var v) && v.ValueKind == JsonValueKind.String ? v.GetString() ?? "" : "";

    // ---- auto-mute ownership ----------------------------------------------------------------------
    // A `pactl list sink-inputs` block belongs to liascape-player when its process is the player (pid from
    // `hello`), its node is one of the player's (`liascape-player-bus*`, a scene worker's `liascape-player-scene.<id>`),
    // it targets the `liascape-player-bus` sink, or its application.name is `liascape-player` (the player's own mpv
    // streams and its scene workers' carry that too).
    public static bool IsOwnStream(string block, int? playerPid, string? busSinkIndex)
    {
        foreach (var raw in block.Split('\n'))
        {
            var t = raw.Trim();
            if (playerPid is int pid && Quoted(t, "application.process.id") == pid.ToString()) return true;
            // the bus (`liascape-player-bus*`) and every scene worker's stream (`liascape-player-scene.<id>` —
            // its own process, so the pid check above misses it)
            if (Quoted(t, "node.name") is { } node && node.StartsWith("liascape-player-", StringComparison.Ordinal)) return true;
            if (Quoted(t, "target.object") == "liascape-player-bus") return true;
            if (Quoted(t, "application.name") == "liascape-player") return true;
            if (busSinkIndex != null && t.StartsWith("Sink: ", StringComparison.Ordinal) && t[6..].Trim() == busSinkIndex) return true;
        }
        return false;
    }

    private static string? Quoted(string line, string key)
    {
        var prefix = key + " = \"";
        return line.StartsWith(prefix, StringComparison.Ordinal) ? line[prefix.Length..].TrimEnd('"') : null;
    }

    // (player pid, index of the `liascape-player-bus` sink) for IsOwnStream — both optional.
    public static Func<string, bool> OwnStreamFilter()
    {
        var client = C;
        int? pid = client.PlayerPid;
        if (pid == null && client.SocketExists) { client.TryCall("hello", null, LiascapePlayerClient.QuickMs); pid = client.PlayerPid; }
        string? bus = null;
        try
        {
            var sinks = ChildProcess.RunAsync("pactl", ["list", "short", "sinks"], TimeSpan.FromSeconds(5)).GetAwaiter().GetResult();
            foreach (var line in sinks.Out.Split('\n'))
            {
                var cols = line.Split('\t');
                if (cols.Length > 1 && cols[1].Trim() == "liascape-player-bus") { bus = cols[0].Trim(); break; }
            }
        }
        catch { }
        return block => IsOwnStream(block, pid, bus);
    }
}
