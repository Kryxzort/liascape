using System;
using System.Collections.Generic;
using System.IO;
using System.Linq;
using System.Text.Json;
using System.Threading.Tasks;
using Liascape.Helpers;
using Liascape.Models;

namespace Liascape.Player;

// The adapter's program half (`.claude/rules/backend/player-adapter.md` § Rotation,
// `docs/player/adapter.md`). A rotation session — Play / play-from of a playlist,
// a timed or advance-on-end one, Play All with more than one item — is ONE player program, `prog:main` on `out:*`:
// the player keeps its clock, its order, its history and every rule of § Rotation (recipes/program/), and keeps
// rotating with the app closed. The backend only (a) turns the playlist + the settings into the program's spec
// (`BuildSpec` — the settings stay the backend's: the override ?? global resolver writes `defaults` and the per-item props), (b) sends
// the user switches as thin verbs, (c) sends every live edit as a `set prog:main.<prop>` (coalescible, ordered with
// every other player mutation on LiascapePlayerMedia's queue) and (d) mirrors what plays from the program's events
// (`program.current` → the UI's `wallpaper-changed`). A single applied wallpaper stays a plain `transition`.
//
// The mirror (`IsActive`, `CurrentPath`, `CurrentIndex`) is seeded from `state.programs` (`Sync`: serve start, a
// player restart, the first question in a fresh process) and then follows the events. The MODEL (`_model`) is what
// this backend last loaded — the reapply (`Reapply`) re-loads it into a player that lost it (a restart without its snapshot)
// and puts back a prop that differs; a backend that didn't load the program (it restarted) has no model and leaves the
// player's program as it is.
public static class LiascapePlayerProgram
{
    public const string Id = "prog:main";

    public sealed record Item(string Path, Dictionary<string, object?> Props, bool Skip);

    public sealed record Spec(List<Item> Items, Dictionary<string, object?> Defaults, string Order /*sequential|shuffle*/,
        string Mode /*timer|on_end*/, long IntervalMs, long MaxMs, bool SeparateScenes, long ScenesAfterMs,
        Dictionary<string, object?> Transition /*enabled, effects, shuffle, duration_ms, duration_max_ms, method*/,
        string Key /*name:<saved> | bar*/, string StartMode /*start_over|resume*/, string WhileParked /*rotate|hold*/);

    // ---- the spec ---------------------------------------------------------------------------------------------
    // `paths` in the playlist bar's order (the player shuffles: `order`), `p` the playlist's settings (its override, its
    // transitions — null = the globals), `intervalSeconds` the timer (advance off) or the minimum (advance on). The
    // maximum and the scene timing come from EffectiveRotation (override ?? global), the transition from
    // TransitionService.Effective + the TransitionMethod setting. `Defaults` = DesiredGlobal; each item carries only
    // what differs from them (an override, its own `af`, a scene's kind/preview/normalization/props/seed, an image's
    // kind) and `Skip` = the pickers' rule (IsSkippedPath: a scene that can't play, a crashed one not whitelisted).
    public static Spec BuildSpec(IReadOnlyList<string> paths, AppSettings s, PlaylistSettings? p, bool shuffle, int intervalSeconds, bool advance,
        string? key = null)
    {
        var rot = PlayerHelper.EffectiveRotation(s, p);
        var defaults = LiascapePlayerMedia.DesiredGlobal(s);
        return new Spec(BuildItems(paths, s, defaults), defaults, shuffle ? "shuffle" : "sequential", advance ? "on_end" : "timer",
            Ms(intervalSeconds), Ms(rot.Max), rot.SeparateScenes, Ms(rot.ScenesAfter), TransitionMap(s, p),
            key ?? KeyOf(PlaylistService.LoadCurrentState()?.Name), PlayerHelper.EffectiveStart(s, p), WhileParkedOf(s));
    }

    // "When no monitor shows the wallpaper" (Expert, O2): RotateWhileParked → the program's `while_parked`.
    public static string WhileParkedOf(AppSettings s) => s.RotateWhileParked ? "rotate" : "hold";

    // The playlist's identity (§ Playlist start): `name:<saved name>` for a loaded/saved playlist, else `bar`.
    public static string KeyOf(string? playlistName) =>
        string.IsNullOrWhiteSpace(playlistName) ? "bar" : "name:" + playlistName.Trim();

    // The program's `transition` map: the effective config (the playlist's when it overrides, else the globals) + method.
    public static Dictionary<string, object?> TransitionMap(AppSettings s, PlaylistSettings? p)
    {
        var c = TransitionService.Effective(s, p);
        string method = (s.TransitionMethod ?? "reveal").Trim().ToLowerInvariant();
        if (method is not ("frozen" or "full-live" or "reveal")) method = "reveal";
        return new Dictionary<string, object?>
        {
            ["enabled"] = c.Enabled,
            ["effects"] = (c.EffectIds ?? []).Distinct().ToList(),
            ["shuffle"] = c.Shuffle,
            ["duration_ms"] = (double)Math.Clamp(c.DurationMs, 0, 10000),
            ["duration_max_ms"] = (double)Math.Clamp(c.DurationMaxMs, 0, 10000),
            ["method"] = method,
        };
    }

    public static List<Item> BuildItems(IReadOnlyList<string> paths, AppSettings s, Dictionary<string, object?>? defaults = null)
    {
        defaults ??= LiascapePlayerMedia.DesiredGlobal(s);
        // asked only for a scene item (a video's skip never depends on it): with no player answering it runs
        // `liascape-player scene-check`, ~55 ms in front of a videos-only playlist's load
        var scenesOk = new Lazy<bool>(() => PlayerStatus.ScenesPlayable(s));
        // each item's fields read its index entry ~4 times: one read of each index for the whole list (LibraryStore.ReadScope)
        using var reads = LibraryStore.ReadScope();
        // DesiredItem kicks a loudness measure for an unmeasured video (normalization on): the program measures nothing
        return BuildItems(paths, defaults, path => LiascapePlayerMedia.DesiredItem(path, s),
            path => PlayerHelper.IsScenePath(path) ? PlayerHelper.SkippedForRotation(path, scenesOk.Value)
                : LibraryService.IsIncompleteWorkshopItem(path)); // a video Steam left empty is skipped too
    }

    // The rule alone (self-test): each item = what a new source of it gets, minus what `defaults` already says.
    internal static List<Item> BuildItems(IReadOnlyList<string> paths, Dictionary<string, object?> defaults,
        Func<string, Dictionary<string, object?>> itemProps, Func<string, bool> skip)
    {
        var items = new List<Item>(paths.Count);
        var seen = new HashSet<string>(StringComparer.Ordinal);
        foreach (var path in paths)
        {
            if (string.IsNullOrEmpty(path) || !seen.Add(path)) continue; // the player's items are a set of paths
            var props = new Dictionary<string, object?>();
            foreach (var (k, v) in itemProps(path))
                if (k != "path" && (!defaults.TryGetValue(k, out var d) || !SameValue(d, v))) props[k] = v;
            items.Add(new Item(path, props, skip(path)));
        }
        return items;
    }

    private static long Ms(int seconds) => Math.Max(0, (long)seconds) * 1000;

    private static JsonElement J(object? v) => JsonSerializer.SerializeToElement(v);
    private static bool SameValue(object? a, object? b) => LiascapePlayerMedia.JsonSame(J(a), J(b));

    // The program node's settable props for `spec` (`key` first: a new key keeps the old playlist's resume point — the
    // player puts it when the key changes, before the items do).
    private static List<(string prop, object? value)> Props(Spec spec) =>
    [
        ("key", spec.Key),
        ("items", ItemsJson(spec.Items)),
        ("defaults", spec.Defaults),
        ("order", spec.Order),
        ("mode", spec.Mode),
        ("interval_ms", (double)spec.IntervalMs),
        ("max_ms", (double)spec.MaxMs),
        ("separate_scenes", spec.SeparateScenes),
        ("scenes_after_ms", (double)spec.ScenesAfterMs),
        ("transition", spec.Transition),
        ("start_mode", spec.StartMode),
        ("while_parked", spec.WhileParked),
    ];

    private static List<Dictionary<string, object?>> ItemsJson(IEnumerable<Item> items) =>
        items.Select(i => new Dictionary<string, object?> { ["path"] = i.Path, ["props"] = i.Props, ["skip"] = i.Skip }).ToList();

    // ---- the mirror (what the player's program is doing) + the model (what this backend loaded) ----------------
    private static readonly object _lock = new();
    private static bool _known;            // the mirror was seeded for this player process (`_gen`)
    private static int _gen = -1;
    // the player process (its Generation) a Play's `program.play` last started a switch on with its events subscribed: its
    // `transition.started` announces what plays, so a restart's own announcement stays out of its way
    // (LiascapePlayerMedia.AnnounceShownAfterRestart)
    private static volatile int _switchedOn = -1;
    internal static bool SwitchedOn(int generation) => _switchedOn == generation;
    private static bool _exists;           // prog:main exists in the player
    private static string? _path;          // what it plays (its last `program.current`)
    private static int _index = -1;
    private static string? _key;           // its `key`, as last set / read
    private static Spec? _model;           // what this backend last loaded (null: nothing of ours — Reapply leaves it alone)
    private static List<string>? _paths;   // its items, as this backend knows them (the model's, or read by Sync)
    private static string? _wantKey;       // a key to set before the next items push (another playlist into the bar)
    private static JsonElement? _sentItems, _sentDefaults; // the last items / defaults sent (a push that changes nothing sends nothing)

    private static LiascapePlayerClient C => LiascapePlayerClient.Shared;

    // A rotation session runs in the player (the UI's `/current.timed`).
    public static bool IsActive
    {
        get
        {
            if (!C.SocketExists) return false;
            EnsureSynced();
            lock (_lock) return _exists;
        }
    }

    // No I/O: the program owns what shows (ReconcileShown must not put a backend switch back over it).
    internal static bool Owns { get { lock (_lock) return _exists || _model != null; } }

    public static string? CurrentPath { get { EnsureSynced(); lock (_lock) return _exists ? _path : null; } }
    // its items' paths as this backend knows them (null: not known — e.g. nothing loaded since a backend restart)
    public static IReadOnlyList<string>? Paths { get { lock (_lock) return _paths?.ToList(); } }
    public static int CurrentIndex { get { EnsureSynced(); lock (_lock) return _exists ? _index : -1; } }

    private static void EnsureSynced()
    {
        bool need;
        lock (_lock) need = !_known || _gen != C.Generation;
        if (need) Sync();
    }

    // serve start / a reconnect / a new player process: seed the mirror from `state.programs` (no writes). Subscribes
    // the events so the mirror (and the UI's `wallpaper-changed`) follows the program from here.
    public static void Sync()
    {
        var client = C;
        if (!client.SocketExists)
        {
            lock (_lock) { _known = true; _gen = client.Generation; _exists = false; _path = null; _index = -1; }
            return;
        }
        LiascapePlayerMedia.Hook();
        client.StartEvents();
        JsonElement st;
        try { st = client.Call("state", null, LiascapePlayerClient.QuickMs); }
        catch (LiascapePlayerException e) { LiascapePlayerClient.Log($"program sync: state failed — {e}"); return; }
        bool exists = false; string? path = null; int index = -1;
        if (st.TryGetProperty("programs", out var progs) && progs.ValueKind == JsonValueKind.Array)
            foreach (var pr in progs.EnumerateArray())
                if (Str(pr, "id") == Id)
                {
                    exists = true;
                    path = pr.TryGetProperty("path", out var pp) && pp.ValueKind == JsonValueKind.String ? pp.GetString() : null;
                    index = pr.TryGetProperty("index", out var ix) && ix.ValueKind == JsonValueKind.Number ? ix.GetInt32() : -1;
                }
        string? key = null; List<string>? paths = null;
        if (exists)
        {
            key = Get(client, "key") is { ValueKind: JsonValueKind.String } k ? k.GetString() : null;
            if (Get(client, "items") is { ValueKind: JsonValueKind.Array } items)
                paths = items.EnumerateArray().Select(i => Str(i, "path")).Where(x => x.Length > 0).ToList();
        }
        lock (_lock)
        {
            _known = true; _gen = client.Generation;
            _exists = exists; _path = path; _index = index; _key = key;
            if (_model == null) _paths = paths; // ours stays ours (the model's paths)
            _sentItems = _sentDefaults = null;   // a new process: compare against what it really holds
        }
    }

    // `serve` start: the mirror, seeded from the player's program (an app restart: it never stopped). A legacy
    // timed_state.json left in the config dir is never read. Guard: scripts/test-liascape-player-adapter.sh § a legacy
    // rotation's files
    public static void Startup()
    {
        Sync();
        if (IsActive) LiascapePlayerClient.Log($"program: the player's rotation plays on ({Path.GetFileName(CurrentPath ?? "")})");
    }

    private static JsonElement? Get(LiascapePlayerClient client, string prop)
    {
        try { return client.Call("get", new Dictionary<string, object?> { ["path"] = $"{Id}.{prop}" }, LiascapePlayerClient.QuickMs).GetProperty("value"); }
        catch (LiascapePlayerException) { return null; }
    }

    // Whether the player has prog:main: false only on its own `no_such_node`; null = no answer (a slow or stalled player
    // is not a player that lost the rotation — re-creating or re-playing on a timeout would restart what plays).
    private static bool? Exists(LiascapePlayerClient client, int timeoutMs)
    {
        try { client.Call("get", new Dictionary<string, object?> { ["path"] = $"{Id}.key" }, timeoutMs); return true; }
        catch (LiascapePlayerException e) when (e.Code == "no_such_node") { return false; }
        catch (LiascapePlayerException) { return null; }
    }

    private static string Str(JsonElement e, string name) =>
        e.ValueKind == JsonValueKind.Object && e.TryGetProperty(name, out var v) && v.ValueKind == JsonValueKind.String ? v.GetString() ?? "" : "";

    // ---- events (LiascapePlayerMedia.OnEvent, the event thread: never blocks) -----------------------------------
    internal static void OnEvent(string kind, JsonElement e)
    {
        if (Str(e, "id") != Id) return;
        switch (kind)
        {
            case "program.created":
                lock (_lock) _exists = true;
                break;
            case "program.destroyed":
                lock (_lock) { _exists = false; _path = null; _index = -1; }
                break;
            case "program.current":
                var path = Str(e, "path");
                int index = e.TryGetProperty("index", out var ix) && ix.ValueKind == JsonValueKind.Number ? ix.GetInt32() : -1;
                lock (_lock) { _exists = true; _path = path.Length > 0 ? path : null; _index = index; }
                if (path.Length > 0)
                    _ = Task.Run(() =>
                    {
                        try { PlayerHelper.OnProgramSwitched(path); } catch (Exception ex) { LiascapePlayerClient.Log($"OnProgramSwitched threw: {ex.Message}"); }
                        LiascapePlayerMedia.UpgradeAfterCommit(); // a stale player restarts onto the new build between switches
                    });
                break;
            case "program.empty":
                LiascapePlayerClient.Log("program: nothing in the rotation can play (program.empty) — the last frame stays");
                break;
            case "program.failed":
                LiascapePlayerClient.Log($"program: {Path.GetFileName(Str(e, "path"))} failed ({Str(e, "reason")}) — the player backs off and skips it");
                break;
        }
    }

    // A new player process (LiascapePlayerMedia.OnRestarted): re-seed the mirror when next asked, Reapply for the program.
    internal static void OnRestarted()
    {
        lock (_lock) _known = false;
        Reapply();
    }

    // ---- load / end ---------------------------------------------------------------------------------------------
    // A Play (`from` start|resume — the effective start mode), a play-from (`index`), a restore. ESSENTIAL (a user's
    // intent, never dropped, a barrier): the program is created (or, when it exists, its key set first — the player
    // keeps the old playlist's resume point — then every other prop), the pause lifted (I1, unless `keepPause`), then
    // `program.play {from}`. The same key already playing + `resume` → the player keeps playing where it is.
    // The task's result: null = loaded and playing, else why not (a restore reports it).
    public static Task<string?> Load(Spec spec, string from, int index, bool keepPause)
    {
        lock (_lock)
        {
            _model = spec;
            _paths = spec.Items.Select(i => i.Path).ToList();
            _wantKey = null;
            _exists = true; // /current.timed at once; the events confirm (or LoadNow clears it on failure)
            _key = spec.Key;
        }
        return LiascapePlayerMedia.QueueEssential<string?>(() =>
        {
            bool switching = false;
            try { return LoadNow(spec, from, index, unpause: !keepPause, out switching); }
            catch (Exception e) { LiascapePlayerClient.Log($"program: loading the rotation threw — {e.Message}"); return e.Message; }
            finally
            {
                // A Play that starts no switch (the same playlist resumed where it plays, nothing playable, a load that
                // failed) gets no `program.current`: every page is told what plays now instead, so a pressed Play's
                // "Starting" ends (the UI's store startPlay waits for the next wallpaper-changed). Off the queue's worker,
                // which must not wait on the player's answer; skipped when anything announced a wallpaper meanwhile (a
                // program switch, an Apply: it said so itself, and this answer may be older). Guard: probe-plbar bar:playResume
                if (!switching)
                {
                    int since = PlayerHelper.WallpaperAnnouncements;
                    _ = Task.Run(() => PlayerHelper.AnnounceWallpaperIf(LiascapePlayerMedia.CurrentPathOrLast(), since));
                }
            }
        });
    }

    // `switching`: `program.play` started a switch (its reply names the switch's corr); its `program.current` follows
    private static string? LoadNow(Spec spec, string from, int index, bool unpause, out bool switching)
    {
        switching = false;
        var s = SettingsService.Load();
        if (LiascapePlayerMedia.Ready(s) is not { } client)
        {
            LiascapePlayerClient.Log("program: no liascape-player to load the rotation into");
            lock (_lock) _exists = false;
            return $"no liascape-player to load it into ({C.LastError ?? "it didn't start"})";
        }
        LiascapePlayerMedia.ForgetIntent();
        var props = Props(spec);
        if (Exists(client, 2000) is not bool exists)
        {
            LiascapePlayerClient.Log("program: the player didn't answer — the rotation isn't loaded (R81 re-applies when it does)");
            return "liascape-player didn't answer";
        }
        try
        {
            if (!exists)
            {
                client.Call("create", new Dictionary<string, object?>
                {
                    ["kind"] = "program",
                    ["id"] = Id,
                    ["props"] = props.ToDictionary(x => x.prop, x => x.value),
                });
            }
            else
            {
                foreach (var (prop, value) in props) SetProp(client, prop, value, throwOnError: prop == "items");
                SetProp(client, "keep", false); // a Play starts the rotation: "keep playing this one" ends
            }
            lock (_lock) { _sentItems = J(props.First(x => x.prop == "items").value); _sentDefaults = J(spec.Defaults); _known = true; _gen = client.Generation; }
            if (unpause)
                client.TryCall("set", new Dictionary<string, object?> { ["path"] = "player.paused", ["value"] = false }, LiascapePlayerClient.QuickMs);
            var args = new Dictionary<string, object?> { ["id"] = Id, ["from"] = from };
            if (from == "index") args["index"] = Math.Max(0, index);
            var res = client.Call("program.play", args);
            switching = Str(res, "corr").Length > 0;
            // only a switch whose start will be heard: one sent before the event subscription landed (Ready's 1 s wait ran
            // out) leaves the restart's announcement to end the pressed Play's "Starting". Guard: player-selftest
            // UnheardPlaySwitchAssertions
            if (switching && client.WaitSubscribed(0)) _switchedOn = client.Generation;
            LiascapePlayerClient.Log($"program: {(exists ? "reloaded" : "loaded")} {spec.Items.Count} items ({spec.Key}, {spec.Mode}, {spec.Order}), play {from}"
                + (from == "index" ? $" {index}" : "") + $" → {Path.GetFileName(Str(res, "path"))}"
                + (res.TryGetProperty("resumed", out var r) && r.ValueKind == JsonValueKind.True ? " (resumed)" : ""));
            return null;
        }
        catch (LiascapePlayerException e)
        {
            LiascapePlayerClient.Log($"program: loading the rotation failed — {e}");
            if (!exists) lock (_lock) _exists = Exists(client, LiascapePlayerClient.QuickMs) == true;
            return e.Message;
        }
        finally { LiascapePlayerMedia.InvalidateSources(); }
    }

    private static bool SetProp(LiascapePlayerClient client, string prop, object? value, bool throwOnError = false)
    {
        try
        {
            client.Call("set", new Dictionary<string, object?> { ["path"] = $"{Id}.{prop}", ["value"] = value }, 2000);
            return true;
        }
        catch (LiascapePlayerException e) when (!throwOnError)
        {
            LiascapePlayerClient.Log($"program: set {prop} failed — {e}");
            return false;
        }
    }

    // A single wallpaper replaces the rotation (`Apply`): `destroy prog:main` (the player keeps its resume point; a
    // pre-Running armed switch is cancelled, what shows stays) — queued before the switch. Sent too while the mirror isn't
    // seeded for this player (its `state` read failed): a program it never saw would rotate away from the wallpaper. No
    // I/O here (callers hold PlayerHelper._lock); a destroy with no program is a `no_such_node` DestroyNow ignores.
    public static void End()
    {
        bool had;
        lock (_lock)
        {
            had = _exists || _model != null || !_known || _gen != C.Generation;
            _model = null; _paths = null; _exists = false; _path = null; _index = -1; _wantKey = null;
        }
        if (!had) return;
        LiascapePlayerMedia.QueueEssential(DestroyNow);
    }

    // a `destroy` a stalled player never got (the single wallpaper's switch after it is lost too): the rotation would
    // carry on once it answers and take the screen from the wallpaper the stall put back — LiascapePlayerMedia's
    // ReconcileAfterStall sends it again first (RetryLostDestroy)
    private static volatile bool _destroyLost;

    private static void DestroyNow()
    {
        var client = C;
        if (!client.SocketExists) return;
        try { client.Call("destroy", new Dictionary<string, object?> { ["id"] = Id }, LiascapePlayerClient.QuickMs); _destroyLost = false; }
        catch (LiascapePlayerException e) when (e.Code == "no_such_node") { _destroyLost = false; }
        catch (LiascapePlayerException e)
        {
            LiascapePlayerClient.Log($"program: destroy failed — {e}");
            if (e.Code == "timeout") { _destroyLost = true; LiascapePlayerMedia.LostToStall("program: destroy"); }
        }
    }

    // On the queue's worker. Only while the backend still owns no rotation (a newer one loaded since: it stands).
    internal static void RetryLostDestroy()
    {
        if (!_destroyLost || Owns) { _destroyLost = false; return; }
        LiascapePlayerClient.Log("program: sending the destroy the stall swallowed");
        DestroyNow();
    }

    // `stop` (the player destroys every program itself): forget it.
    public static void Forget()
    {
        lock (_lock) { _model = null; _paths = null; _exists = false; _path = null; _index = -1; _wantKey = null; _sentItems = _sentDefaults = null; }
    }

    // `previous` at the session's first item has nothing before it (the player's `can_prev` false — it counts a switch still on its
    // way, so a `next` then a `previous` a moment later is not a no-op): the keybind must not lift a user pause
    // (PlayerHelper resumes first) for a switch that cannot happen. False when it can't tell.
    public static bool PrevIsNoOp()
    {
        var client = C;
        if (!client.SocketExists) return false;
        try
        {
            var st = client.Call("state", null, LiascapePlayerClient.QuickMs);
            if (st.TryGetProperty("programs", out var progs) && progs.ValueKind == JsonValueKind.Array)
                foreach (var pr in progs.EnumerateArray())
                    if (Str(pr, "id") == Id && pr.TryGetProperty("can_prev", out var cp) && cp.ValueKind == JsonValueKind.False)
                        return true;
        }
        catch (LiascapePlayerException) { }
        return false;
    }

    // The running rotation's play order as the player keeps it (`state.programs[]`): what plays, the history before it
    // (oldest first) and what successive nexts play to the cycle's end (`upcoming`, the player's `Order::upcoming`).
    // null with no rotation, no player or no answer. Read by the quick switcher's list (SwitcherOps.List).
    public sealed record PlayOrder(string Path, List<string> Played, List<string> Upcoming, List<string> Cycle);
    public static PlayOrder? CurrentPlayOrder()
    {
        var client = C;
        if (!client.SocketExists) return null;
        try
        {
            var st = client.Call("state", null, LiascapePlayerClient.QuickMs);
            if (!st.TryGetProperty("programs", out var progs) || progs.ValueKind != JsonValueKind.Array) return null;
            foreach (var pr in progs.EnumerateArray())
            {
                if (Str(pr, "id") != Id || Str(pr, "path") is not { Length: > 0 } path) continue;
                List<string> Paths(string name) => pr.TryGetProperty(name, out var a) && a.ValueKind == JsonValueKind.Array
                    ? [.. a.EnumerateArray().Where(x => x.ValueKind == JsonValueKind.String).Select(x => x.GetString()!)]
                    : [];
                var history = Paths("history");
                int hi = pr.TryGetProperty("history_index", out var h) && h.TryGetInt32(out var hv) ? hv : history.Count - 1;
                return new PlayOrder(path, [.. history.Take(Math.Clamp(hi, 0, history.Count))], Paths("upcoming"), Paths("order"));
            }
        }
        catch (LiascapePlayerException) { }
        return null;
    }

    // ---- keep ("keep playing this one" — `liascape toggle-loop-current`) -----------------------------------------------
    // The program's `keep` prop: no rotation away from the current item (it loops) until lifted. It lives in the player
    // (program.json — a player restart keeps it; a backend restart never touches it: Props/Reapply don't carry it); a
    // Play of a playlist (LoadNow) lifts it. Toggled ESSENTIAL (ordered after any switch queued before the keybind) and
    // waited for: null = no rotation to hold (no prog:main) or no answer, else the new value.
    public static bool? ToggleKeep()
    {
        var t = LiascapePlayerMedia.QueueEssential<bool?>(() =>
        {
            var client = C;
            if (!client.SocketExists) return null;
            if (Get(client, "keep") is not { } have) return null; // no_such_node (no rotation) or no answer
            bool want = have.ValueKind != JsonValueKind.True;
            if (!SetProp(client, "keep", want)) return null;
            LiascapePlayerClient.Log($"program: keep {(want ? "on — the rotation holds" : "off — the rotation resumes")} ({Path.GetFileName(CurrentPath ?? "")})");
            return want;
        });
        return t.Wait(5000) ? t.Result : null;
    }

    // `prog:main.keep` now (false: off, or no rotation). A quick read for /current.
    public static bool Kept()
    {
        if (!C.SocketExists || !IsActive) return false;
        return Get(C, "keep") is { ValueKind: JsonValueKind.True };
    }

    // ---- user switches (thin verbs; essential — a keybind's intent) -------------------------------------------
    // A pause stays as the caller left it (PlayerHelper.ResumeForRotation): in a pause the player plays the
    // switch's transition on the still frames and B stays paused on its first frame.
    public static void Next() => Verb("next");
    public static void Prev() => Verb("prev");
    public static void Random() => Verb("random");

    private static void Verb(string verb) => LiascapePlayerMedia.QueueEssential(() =>
    {
        var client = C;
        if (!client.SocketExists) return;
        var args = new Dictionary<string, object?> { ["id"] = Id };
        try
        {
            var res = client.Call("program." + verb, args);
            if (res.TryGetProperty("corr", out var c) && c.ValueKind == JsonValueKind.Null)
                LiascapePlayerClient.Log($"program.{verb}: nothing to do" + (verb == "prev" ? " (the session's first item)" : ""));
        }
        catch (LiascapePlayerException e) when (e.Code == "no_such_node")
        {
            // the player lost it (a restart without its snapshot) and Reapply hasn't caught up yet: load ours, then the verb
            Spec? model; int at;
            lock (_lock) { model = _model; at = _paths?.IndexOf(_path ?? "") ?? -1; }
            if (model == null) { LiascapePlayerClient.Log($"program.{verb}: the player has no rotation"); lock (_lock) _exists = false; return; }
            LoadNow(model, at >= 0 ? "index" : "start", Math.Max(0, at), unpause: false, out _);
            try { client.Call("program." + verb, args); } catch (LiascapePlayerException e2) { LiascapePlayerClient.Log($"program.{verb} failed — {e2}"); }
        }
        catch (LiascapePlayerException e) { LiascapePlayerClient.Log($"program.{verb} failed — {e}"); }
        finally { LiascapePlayerMedia.InvalidateSources(); }
    });

    // ---- live edits (coalescible per prop group: the newest wins; ordered with every other player mutation) -------
    // Each updates the model at once and sends only while the program exists. "Settings apply live": the player applies
    // each exactly as § Rotation says (a new minimum re-arms to the same B, an interval keeps the proportional
    // remaining, an edit never resets the play time — recipes/program configure).
    public static void SetRotation(int intervalSeconds, bool advance)
    {
        string mode = advance ? "on_end" : "timer"; long ms = Ms(intervalSeconds);
        Update(m => m with { Mode = mode, IntervalMs = ms });
        SetProps("program:rotation", [("mode", mode), ("interval_ms", (double)ms)]);
    }

    public static void SetLimits(int maxSeconds, bool separate, int scenesAfterSeconds)
    {
        long max = Ms(maxSeconds), after = Ms(scenesAfterSeconds);
        Update(m => m with { MaxMs = max, SeparateScenes = separate, ScenesAfterMs = after });
        SetProps("program:limits", [("max_ms", (double)max), ("separate_scenes", separate), ("scenes_after_ms", (double)after)]);
    }

    // The effective transition of the playing playlist (its own under its override, else the globals) + the method.
    public static void SetTransition()
    {
        var t = TransitionMap(SettingsService.Load(), PlaylistService.LoadCurrentState()?.Settings);
        Update(m => m with { Transition = t });
        SetProps("program:transition", [("transition", t)]);
    }

    public static void SetOrder(bool shuffle)
    {
        string order = shuffle ? "shuffle" : "sequential";
        Update(m => m with { Order = order });
        SetProps("program:order", [("order", order)]);
    }

    // "When the playlist starts again" — read at the next start only, never jumps the current play.
    public static void SetStartMode(string mode)
    {
        string sm = AppSettings.PlaylistStartMode(mode);
        Update(m => m with { StartMode = sm });
        SetProps("program:start", [("start_mode", sm)]);
    }

    // "When no monitor shows the wallpaper" — live: both clocks keep counting (rotate) or stop until an output returns (hold).
    public static void SetWhileParked(bool rotate)
    {
        string wp = rotate ? "rotate" : "hold";
        Update(m => m with { WhileParked = wp });
        SetProps("program:parked", [("while_parked", wp)]);
    }

    // The playlist bar changed (a reorder, an add/remove, a trash/undo, another playlist loaded into it): the items,
    // rebuilt from the paths + the skip flags. `key` (the bar's playlist identity) changing → set first, so the player
    // keeps the old playlist's resume point (§ Playlist start: "Save as" / loading another playlist).
    public static void SetItems(IReadOnlyList<string> paths, string? key = null)
    {
        lock (_lock)
        {
            _paths = paths.Where(x => !string.IsNullOrEmpty(x)).Distinct().ToList();
            if (key != null && key != _key) _wantKey = key;
        }
        PushItems();
    }

    // An item's own values changed (an override, a loudness landed, scene props, a crash mark, a whitelist): its
    // props in the items → the next B of it. Coalesced with every other items push (one rebuild covers them all).
    public static void PushItem(string path)
    {
        lock (_lock)
            if (_paths != null ? !_paths.Any(x => SamePath(x, path)) : !Unseeded()) return; // unseeded: PushItemsNow reads them
        PushItems();
    }

    public static void PushItems()
    {
        lock (_lock) if (!_exists && _model == null && !Unseeded()) return;
        LiascapePlayerMedia.QueueSet("program:items", PushItemsNow);
    }

    // The mirror isn't seeded for this player process yet — a one-shot CLI (`liascape volume up` with the app
    // closed) has asked nothing before its push. The push is queued anyway; on the queue's worker it seeds the mirror
    // first (EnsureSynced) and drops out when the player has no program. Under `_lock`.
    private static bool Unseeded() => !_known || _gen != C.Generation;

    private static void PushItemsNow()
    {
        EnsureSynced();
        var client = C;
        List<string>? paths; string? wantKey;
        lock (_lock) { if (!_exists) return; paths = _paths; wantKey = _wantKey; }
        if (!client.SocketExists) return;
        if (paths == null)
        {
            // a program this backend didn't load (it restarted): its own items
            if (Get(client, "items") is not { ValueKind: JsonValueKind.Array } cur) return;
            paths = cur.EnumerateArray().Select(i => Str(i, "path")).Where(x => x.Length > 0).ToList();
            lock (_lock) _paths ??= paths;
        }
        if (wantKey != null && SetProp(client, "key", wantKey))
            lock (_lock) { _key = wantKey; if (_wantKey == wantKey) _wantKey = null; if (_model != null) _model = _model with { Key = wantKey }; }
        var s = SettingsService.Load();
        var items = BuildItems(paths, s);
        var json = J(ItemsJson(items));
        JsonElement? sent;
        lock (_lock) sent = _sentItems;
        if (sent is { } prev && LiascapePlayerMedia.JsonSame(prev, json)) return;
        if (items.Count == 0) return; // an empty bar: the rotation keeps its items (a playlist emptied plays on, as today)
        if (SetProp(client, "items", ItemsJson(items)))
            lock (_lock) { _sentItems = json; if (_model != null) _model = _model with { Items = items }; }
    }

    // The globals changed (/settings, the volume key, the mute): the next B's defaults.
    public static void PushDefaults()
    {
        lock (_lock) if (!_exists && _model == null && !Unseeded()) return;
        LiascapePlayerMedia.QueueSet("program:defaults", () =>
        {
            EnsureSynced();
            var client = C;
            lock (_lock) if (!_exists) return;
            if (!client.SocketExists) return;
            var d = LiascapePlayerMedia.DesiredGlobal(SettingsService.Load());
            var json = J(d);
            JsonElement? sent;
            lock (_lock) sent = _sentDefaults;
            if (sent is { } prev && LiascapePlayerMedia.JsonSame(prev, json)) return;
            if (SetProp(client, "defaults", d))
                lock (_lock) { _sentDefaults = json; if (_model != null) _model = _model with { Defaults = d }; }
        });
    }

    private static void Update(Func<Spec, Spec> f)
    {
        lock (_lock) if (_model != null) _model = f(_model);
    }

    private static void SetProps(string key, List<(string prop, object? value)> props)
    {
        lock (_lock) if (!_exists && _model == null) return;
        LiascapePlayerMedia.QueueSet(key, () =>
        {
            var client = C;
            lock (_lock) if (!_exists) return;
            if (!client.SocketExists) return;
            foreach (var (prop, value) in props) SetProp(client, prop, value);
        });
    }

    // ---- reapply after a restart / stall ------------------------------------------------------------------------
    // A new player process or the stall breaker closing: our model back on the player. Absent (a restart without its
    // snapshot — the supervisor's 4th restart in a minute) → loaded again at the item it was on; present → each prop
    // that differs from the model (with its items + defaults recomputed now) is set. No model (this backend didn't
    // load the program) → the player's own program stands.
    public static void Reapply()
    {
        lock (_lock) if (_model == null) return;
        LiascapePlayerMedia.QueueSet("program:reapply", ReapplyNow);
    }

    private static void ReapplyNow()
    {
        var client = C;
        Spec? model; string? path; List<string>? paths;
        lock (_lock) { model = _model; path = _path; paths = _paths; }
        if (model == null || !client.SocketExists) return;
        var s = SettingsService.Load();
        var defaults = LiascapePlayerMedia.DesiredGlobal(s);
        model = model with { Defaults = defaults, Items = BuildItems(paths ?? model.Items.Select(i => i.Path).ToList(), s, defaults) };
        lock (_lock) _model = model;
        var has = Exists(client, 2000);
        if (has == null) return; // no answer: the breaker closing runs this again
        if (has == false)
        {
            int at = path != null ? model.Items.FindIndex(i => SamePath(i.Path, path)) : -1;
            LiascapePlayerClient.Log($"program: liascape-player has no rotation any more (restarted without its snapshot) — loading it again"
                + (at >= 0 ? $" at {Path.GetFileName(path)}" : " from the start"));
            LoadNow(model, at >= 0 ? "index" : "start", Math.Max(0, at), unpause: false, out _);
            return;
        }
        int sent = 0;
        foreach (var (prop, value) in Props(model))
        {
            var want = J(value);
            if (Get(client, prop) is { } have && LiascapePlayerMedia.JsonSame(have, want)) continue;
            if (SetProp(client, prop, value)) sent++;
        }
        lock (_lock) { _sentItems = J(ItemsJson(model.Items)); _sentDefaults = J(model.Defaults); }
        if (sent > 0) LiascapePlayerClient.Log($"program: re-applied {sent} rotation setting(s) (R81)");
    }

    private static bool SamePath(string a, string b)
    {
        if (a == b) return true;
        try { return Path.GetFullPath(a).TrimEnd('/') == Path.GetFullPath(b).TrimEnd('/'); } catch { return false; }
    }
}
