using System;
using System.Collections.Concurrent;
using System.Collections.Generic;
using System.IO;
using System.Linq;
using System.Text.Json;
using System.Threading.Tasks;
using Liascape.Helpers;
using Liascape.Models;
using static Liascape.Player.LiascapePlayerProgram;

namespace Liascape.Player;

// One player program and its mirror: `prog:main` on `outs:all` (All's rotation, `All`), or `prog:<screen id>` on
// `outs:<screen id>` (a screen's own playlist, `For`). How a program is loaded, mirrored and re-applied:
// LiascapePlayerProgram (the spec, and the facade over `All` that every caller of All's rotation uses).
public sealed class PlayerProgram
{
    public string Id { get; }
    // the player alias it switches (fixed at create)
    public string Outputs { get; }
    // "all" or the screen's id: where its switches are announced, whose playlist state it plays
    public string Target { get; }

    private PlayerProgram(string id, string outputs, string target) { Id = id; Outputs = outputs; Target = target; }

    public static PlayerProgram All { get; } = new(LiascapePlayerProgram.Id, LiascapePlayerScreens.Alias("all"), "all");

    private static readonly ConcurrentDictionary<string, PlayerProgram> _screens = new(StringComparer.Ordinal);

    // a screen's own program (one per screen id, kept for the process)
    public static PlayerProgram For(string screenId) =>
        screenId == "all" ? All : _screens.GetOrAdd(screenId, id => new PlayerProgram("prog:" + id, LiascapePlayerScreens.Alias(id), id));

    // All's and every screen's this process has met
    public static IReadOnlyList<PlayerProgram> Known => [All, .. _screens.Values.OrderBy(p => p.Id, StringComparer.Ordinal)];

    // Every screen program the player holds (a `state` read's `programs`) becomes Known: a process started since it was
    // loaded (an app restart, a one-shot CLI) would leave it out of every push. From the screen sync, whose read it is.
    // Guard: adapter IT § "screens: what plays across replugs, restarts and screens out of use" (volume-up, no backend)
    internal static void Meet(JsonElement st)
    {
        if (st.TryGetProperty("programs", out var progs) && progs.ValueKind == JsonValueKind.Array)
            foreach (var pr in progs.EnumerateArray()) OfEvent(pr);
    }

    // the program a player event is about (its `id`), null when it is none of ours
    internal static PlayerProgram? OfEvent(JsonElement e)
    {
        var id = e.ValueKind == JsonValueKind.Object && e.TryGetProperty("id", out var v) && v.ValueKind == JsonValueKind.String ? v.GetString() ?? "" : "";
        if (id == All.Id) return All;
        return id.StartsWith("prog:", StringComparison.Ordinal) && id.Length > 5 ? For(id[5..]) : null;
    }

    // ---- the mirror (what the player's program is doing) + the model (what this backend loaded) ----------------
    private readonly object _lock = new();
    private bool _known;            // the mirror was seeded for this player process (`_gen` of `_genOf`)
    private int _gen = -1;
    // the client `_gen` counts on: each client counts its own Generation from 1, so a new one (the self-test's private
    // players) starts on a number an old one already reached — the number alone would call a new player seeded
    private LiascapePlayerClient? _genOf;
    // the player process (its Generation) a Play's `program.play` last started a switch on with its events subscribed: its
    // `transition.started` announces what plays, so a restart's own announcement stays out of its way
    // (LiascapePlayerMedia.AnnounceShownAfterRestart)
    private volatile int _switchedOn = -1;
    internal bool SwitchedOn(int generation) => _switchedOn == generation;
    private bool _exists;           // prog:main exists in the player
    private string? _path;          // what it plays (its last `program.current`)
    private int _index = -1;
    private string? _key;           // its `key`, as last set / read
    private Spec? _model;           // what this backend last loaded (null: nothing of ours — Reapply compares it with what is saved)
    private int _epoch;             // bumped by each Load / End / Forget (a live edit only updates _model): ReapplyNow's check
    private List<string>? _paths;   // its items, as this backend knows them (the model's, or read by Sync)
    private string? _wantKey;       // a key to set before the next items push (another playlist into the bar)
    // the bar as it was before each edit the player may not have: what a rotation must still hold to take the bar as it is
    // (TakeMissed; a model takes the edits itself, but goes with the app). `_barWasUntil`: when they lapse
    // (Environment.TickCount64; MaxValue while the last edit isn't on the player). Kept for the next app (Helpers/MissedEdits)
    // only while no player takes them (KeepMissed)
    private List<MissedEdits.Before> _barWas = [];
    private long _barWasUntil;
    private int _barWasTaken; // how many of them came before the last edit the player took: the next one is the list it holds
    // "keep playing this one" as the player has it (its `keep`; no event names a change of it, so each of ours is noted here and
    // another process's is read: ReadHold). `_keepN`: how often it was noted, so an older answer never replaces a newer one.
    // `_loading`: Plays still on their way, which end it. `_said`: what the pages were last told
    // `_holdRead`: one read of it at a time, from the question until it is noted, so the last answer counts (the worker may wait
    // for another's, QuickMs at most each)
    private readonly object _holdRead = new();
    private bool _keep, _said;
    private int _keepN, _loading;
    private volatile bool _keepUnsure; // a request of ours for it failed (a stall): the player may have taken it all the same
    private JsonElement? _sentItems, _sentDefaults; // the last items / defaults sent (a push that changes nothing sends nothing)

    private LiascapePlayerClient C => LiascapePlayerClient.Shared;

    // A rotation session runs in the player (the UI's `/current.timed`).
    public bool IsActive
    {
        get
        {
            if (!C.SocketExists) return false;
            EnsureSynced();
            lock (_lock) return _exists;
        }
    }

    // No I/O: the program owns what shows (ReconcileShown must not put a backend switch back over it).
    internal bool Owns { get { lock (_lock) return _exists || _model != null; } }

    // A save is this rotation's: it runs, or this backend loaded it and no player answers just now (its restart). The model
    // takes the edit then, and the new player gets it (Reapply). Guard: player-selftest RestartedSettingsAssertions
    internal bool TakesEdits => IsActive || Owns;

    public string? CurrentPath { get { EnsureSynced(); lock (_lock) return _exists ? _path : null; } }
    // its items' paths as this backend knows them (null: not known — e.g. nothing loaded since a backend restart)
    public IReadOnlyList<string>? Paths { get { lock (_lock) return _paths?.ToList(); } }
    public int CurrentIndex { get { EnsureSynced(); lock (_lock) return _exists ? _index : -1; } }

    private void EnsureSynced()
    {
        bool need;
        lock (_lock) need = !SeededFor(C);
        if (need) Sync();
    }

    // serve start / a reconnect / a new player process: seed the mirror from `state.programs` (no writes). Subscribes
    // the events so the mirror (and the UI's `wallpaper-changed`) follows the program from here.
    public void Sync()
    {
        var client = C;
        if (!client.SocketExists)
        {
            // nobody was asked: a player that starts now may bring a rotation back, so its first `state` still decides
            lock (_lock) { _known = false; _exists = false; _path = null; _index = -1; }
            return;
        }
        LiascapePlayerMedia.Hook();
        client.StartEvents();
        lock (_holdRead) if (!Seed(client)) return;
        SayHold();
    }

    // (under `_holdRead`) false: no answer
    private bool Seed(LiascapePlayerClient client)
    {
        JsonElement st;
        int keepN; lock (_lock) keepN = _keepN;
        try { st = client.Call("state", null, LiascapePlayerClient.QuickMs); }
        catch (LiascapePlayerException e) { LiascapePlayerClient.Log($"program sync: state failed — {e}"); return false; }
        bool exists = false, keep = false; string? path = null; int index = -1;
        if (st.TryGetProperty("programs", out var progs) && progs.ValueKind == JsonValueKind.Array)
            foreach (var pr in progs.EnumerateArray())
                if (Str(pr, "id") == Id)
                {
                    exists = true;
                    path = pr.TryGetProperty("path", out var pp) && pp.ValueKind == JsonValueKind.String ? pp.GetString() : null;
                    index = pr.TryGetProperty("index", out var ix) && ix.ValueKind == JsonValueKind.Number ? ix.GetInt32() : -1;
                    keep = pr.TryGetProperty("keep", out var kp) && kp.ValueKind == JsonValueKind.True;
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
            _known = true; _gen = client.Generation; _genOf = client;
            _exists = exists; _path = path; _index = index; _key = key;
            // ours stays ours (the model's paths); else the player's, and an edit it hasn't got waits (`_barWas`)
            if (_model == null) { _paths = paths; _wantKey = null; }
            _sentItems = _sentDefaults = null;   // a new process: compare against what it really holds
            if (keepN == _keepN) _keep = keep;
        }
        return true;
    }

    // `serve` start: the mirror, seeded from the player's program (an app restart: it never stopped). A legacy
    // timed_state.json left in the config dir is never read. Guard: scripts/test-liascape-player-adapter.sh § a legacy
    // rotation's files
    public void Startup()
    {
        Sync();
        if (IsActive) LiascapePlayerClient.Log($"program: the player's rotation plays on ({Path.GetFileName(CurrentPath ?? "")})");
    }

    private JsonElement? Get(LiascapePlayerClient client, string prop)
    {
        try { return client.Call("get", new Dictionary<string, object?> { ["path"] = $"{Id}.{prop}" }, LiascapePlayerClient.QuickMs).GetProperty("value"); }
        catch (LiascapePlayerException) { return null; }
    }

    // Whether the player has prog:main: false only on its own `no_such_node`; null = no answer (a slow or stalled player
    // is not a player that lost the rotation — re-creating or re-playing on a timeout would restart what plays).
    private bool? Exists(LiascapePlayerClient client, int timeoutMs)
    {
        try { client.Call("get", new Dictionary<string, object?> { ["path"] = $"{Id}.key" }, timeoutMs); return true; }
        catch (LiascapePlayerException e) when (e.Code == "no_such_node") { return false; }
        catch (LiascapePlayerException) { return null; }
    }

    private string Str(JsonElement e, string name) =>
        e.ValueKind == JsonValueKind.Object && e.TryGetProperty(name, out var v) && v.ValueKind == JsonValueKind.String ? v.GetString() ?? "" : "";

    // ---- events (LiascapePlayerMedia.OnEvent, the event thread: never blocks) -----------------------------------
    internal void OnEvent(string kind, JsonElement e)
    {
        if (Str(e, "id") != Id) return;
        switch (kind)
        {
            case "program.created":
                lock (_lock) _exists = true;
                break;
            case "program.destroyed":
                lock (_lock) { _exists = false; _path = null; _index = -1; NoteHold(false); }
                SayHold();
                break;
            case "program.current":
                var path = Str(e, "path");
                int index = e.TryGetProperty("index", out var ix) && ix.ValueKind == JsonValueKind.Number ? ix.GetInt32() : -1;
                lock (_lock) { _exists = true; _path = path.Length > 0 ? path : null; _index = index; }
                if (path.Length > 0)
                    _ = Task.Run(() =>
                    {
                        try { PlayerHelper.OnProgramSwitched(path, Target); } catch (Exception ex) { LiascapePlayerClient.Log($"OnProgramSwitched threw: {ex.Message}"); }
                        ReadHold(); // another process's Play ends it too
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
    internal void OnRestarted()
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
    public Task<string?> Load(Spec spec, string from, int index, bool keepPause)
    {
        lock (_lock)
        {
            _model = spec;
            _epoch++;
            _paths = spec.Items.Select(i => i.Path).ToList();
            _wantKey = null; _barWas.Clear();
            _loading++;
            _exists = true; // /current.timed at once; the events confirm (or LoadNow clears it on failure)
            _key = spec.Key;
        }
        SayHold(); // a Play ends it: said now, so no view sent before the player has the Play brings it back on a page
        DropMissed(); // the items of a Play are its own, for the next app too
        return LiascapePlayerMedia.QueueEssential<string?>(() =>
        {
            bool switching = false;
            try { return LoadNow(spec, from, index, unpause: !keepPause, out switching); }
            catch (Exception e) { LiascapePlayerClient.Log($"program: loading the rotation threw — {e.Message}"); return e.Message; }
            finally
            {
                lock (_lock) _loading--;
                SayHold();
                // A Play that starts no switch (the same playlist resumed where it plays, nothing playable, a load that
                // failed) gets no `program.current`: every page is told what plays now instead, so a pressed Play's
                // "Starting" ends (the UI's store startPlay waits for the next wallpaper-changed). Off the queue's worker,
                // which must not wait on the player's answer; skipped when anything announced a wallpaper meanwhile (a
                // program switch, an Apply: it said so itself, and this answer may be older). Guard: probe-plbar bar:playResume
                if (!switching)
                {
                    int since = PlayerHelper.WallpaperAnnouncements;
                    _ = Task.Run(() => PlayerHelper.AnnounceWallpaperIf(LiascapePlayerMedia.CurrentPathOrLast(Target), since, Target));
                }
            }
        });
    }

    // `switching`: `program.play` started a switch (its reply names the switch's corr); its `program.current` follows
    private string? LoadNow(Spec spec, string from, int index, bool unpause, out bool switching)
    {
        switching = false;
        var s = SettingsService.Load();
        // a resumed Play goes on, as a rule, with the very wallpaper the player restores: that one opens right away
        if (LiascapePlayerMedia.Ready(s, from == "resume" ? null : Outputs) is not { } client)
        {
            LiascapePlayerClient.Log("program: no liascape-player to load the rotation into");
            lock (_lock) _exists = false;
            return $"no liascape-player to load it into ({C.LastError ?? "it didn't start"})";
        }
        LiascapePlayerMedia.ForgetIntent(Target);
        var props = Props(spec);
        if (Exists(client, LiascapePlayerClient.QuickMs) is not bool exists)
        {
            LiascapePlayerClient.Log("program: the player didn't answer — the rotation isn't loaded (R81 re-applies when it does)");
            return "liascape-player didn't answer";
        }
        try
        {
            // its outputs are fixed at create: a program on others (a snapshot from before the screens) is made again
            if (exists && Get(client, "outputs") is { ValueKind: JsonValueKind.String } o && o.GetString() != Outputs)
            {
                LiascapePlayerClient.Log($"program: {Id} runs on {o.GetString()}, not {Outputs} — made again");
                client.Call("destroy", new Dictionary<string, object?> { ["id"] = Id }, LiascapePlayerClient.QuickMs);
                exists = false;
            }
            if (!exists)
            {
                var create = props.ToDictionary(x => x.prop, x => x.value);
                create["outputs"] = Outputs;
                client.Call("create", new Dictionary<string, object?>
                {
                    ["kind"] = "program",
                    ["id"] = Id,
                    ["props"] = create,
                }, LiascapePlayerClient.QuickMs);
                lock (_lock) NoteHold(false);
            }
            else
            {
                // a refused key fails the load too: the items after it would take the old playlist's resume point
                foreach (var (prop, value) in props) SetProp(client, prop, value, throwOnError: prop is "key" or "items");
                // a Play starts the rotation: "keep playing this one" ends
                if (SetProp(client, "keep", false)) lock (_lock) NoteHold(false); else _keepUnsure = true;
            }
            lock (_lock) { _sentItems = J(props.First(x => x.prop == "items").value); _sentDefaults = J(spec.Defaults); _known = true; _gen = client.Generation; _genOf = client; }
            if (unpause)
                client.TryCall("set", new Dictionary<string, object?> { ["path"] = "player.paused", ["value"] = false }, LiascapePlayerClient.QuickMs);
            var args = new Dictionary<string, object?> { ["id"] = Id, ["from"] = from };
            if (from == "index") args["index"] = Math.Max(0, index);
            // the layout its first item comes with, as a switch's own (LiascapePlayerMedia.SwitchCore)
            var layout = LiascapePlayerScreens.LayoutFor(Target, LiascapePlayerMedia.Fit(s));
            if (layout is { } l) { args["spans"] = l.Spans; if (l.Fit != null) args["fit"] = l.Fit; }
            // `program.play` and the verbs start a switch: like Switch's own `transition`, the 2 s default (player-adapter.md)
            var res = client.Call("program.play", args);
            switching = Str(res, "corr").Length > 0;
            LiascapePlayerMedia.LayoutSent(Str(res, "corr"), layout?.Spans);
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
        finally
        {
            SayHold();
            LiascapePlayerMedia.InvalidateSources();
            // no switch to bring it: the sync ahead of the load left the layout to it
            if (!switching && LiascapePlayerScreens.LayoutFor(Target, LiascapePlayerMedia.Fit(s)) != null) _ = LiascapePlayerScreens.Sync();
        }
    }

    private bool SetProp(LiascapePlayerClient client, string prop, object? value, bool throwOnError = false)
    {
        try
        {
            client.Call("set", new Dictionary<string, object?> { ["path"] = $"{Id}.{prop}", ["value"] = value }, LiascapePlayerClient.QuickMs);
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
    public void End()
    {
        bool had;
        lock (_lock)
        {
            had = _exists || _model != null || !SeededFor(C);
            _model = null; _paths = null; _exists = false; _path = null; _index = -1; _wantKey = null; _barWas.Clear(); _epoch++;
            NoteHold(false);
        }
        SayHold();
        DropMissed();
        if (!had) return;
        LiascapePlayerMedia.QueueEssential(DestroyNow);
    }

    // The client whose player still owes a `destroy`: a stalled one never got it, or none ran (one that starts brings the
    // rotation back from its snapshot). Left alone it would take the screen from the wallpaper that replaced it, so it is
    // sent before anything else: as the player answers again, as one is met, and ahead of each switch and load
    // (LiascapePlayerMedia's ReconcileAfterStall, OnRestarted, C and Ready). Tied to the client like `_genOf`.
    // Guard: player-selftest EndedWithoutPlayerAssertions
    private volatile LiascapePlayerClient? _destroyLost;

    private void DestroyNow()
    {
        var client = C;
        _destroyLost = client; // until the player says it has none
        if (!client.SocketExists) { LiascapePlayerClient.Log($"program: no player to end {Id} on — the next one is told first"); return; }
        try { client.Call("destroy", new Dictionary<string, object?> { ["id"] = Id }, LiascapePlayerClient.QuickMs); _destroyLost = null; }
        catch (LiascapePlayerException e) when (e.Code == "no_such_node") { _destroyLost = null; }
        catch (LiascapePlayerException e)
        {
            LiascapePlayerClient.Log($"program: destroy failed — {e}");
            if (e.Code == "timeout") LiascapePlayerMedia.LostToStall("program: destroy");
        }
        // a state read before it may have counted the rotation, and its `program.destroyed` can go by unheard
        if (_destroyLost == null) lock (_lock) if (_model == null) { _exists = false; _path = null; _index = -1; }
    }

    // On the queue's worker. A rotation this backend loaded since stands; one the player only restored, or moved on in, doesn't.
    internal void RetryLostDestroy()
    {
        if (_destroyLost is not { } owed) return;
        bool loaded;
        lock (_lock) loaded = _model != null;
        if (loaded || owed != C) { _destroyLost = null; return; }
        if (!owed.SocketExists) return; // still none
        LiascapePlayerClient.Log($"program: sending the destroy of {Id} the player missed");
        DestroyNow();
    }

    // The player holds this program: has the user picked a single wallpaper in its place since (LiascapePlayerProgram.EndReplaced)?
    // Every Play saves its playlist as its target's session (AppOps.PlayPlaylist, PlayOnScreen) before the player has the
    // program, and nothing the playlist does afterwards writes it, so a single wallpaper there was picked later. Null: no,
    // or it can't be told, and the playlist plays on (one this backend loaded; no session, no such screen; a pick that can't
    // play now). Else the target whose wallpaper that pick is, and its path. Read after the player said it holds the program.
    private (string Target, string? Pick)? Replaced()
    {
        lock (_lock) if (_model != null) return null;
        static string? Single(LastSession? s) => s is { Playlist: false, Paths: [{ Length: > 0 } path, ..] } ? path : null;
        var screen = Target == "all" ? null : ScreensService.Load().Screens.FirstOrDefault(s => s.Id == Target);
        if (Target != "all" && screen == null) return null;
        // a screen that follows All has no rotation of its own, whatever All plays
        bool follows = screen is { Follow: true };
        var pick = Single(screen == null || follows ? SettingsService.Load().LastSession : screen.Session);
        var target = follows ? "all" : Target;
        if (pick != null && !LiascapePlayerMedia.CanPutBack(pick, target)) pick = null;
        return pick != null || follows ? (target, pick) : null;
    }

    // On the queue's worker: ended when a pick replaced it. → that pick (its path null: none to show), null = it plays on
    internal (string Target, string? Pick)? EndIfReplaced()
    {
        if (Replaced() is not { } by) return null;
        LiascapePlayerClient.Log($"program: {Id} was replaced while the player was away ({(by.Pick is { } p ? "by " + Path.GetFileName(p) : "its screen follows All")}) — ending it");
        lock (_lock)
        {
            if (_model != null) return null; // played since
            _paths = null; _exists = false; _path = null; _index = -1; _wantKey = null; _barWas.Clear(); _epoch++;
            NoteHold(false);
        }
        SayHold();
        DropMissed(); // the bar edited before the pick or after it: the next Play's alone
        DestroyNow();
        return by;
    }

    // `stop` (the player destroys every program itself): forget it.
    public void Forget()
    {
        lock (_lock) { _model = null; _paths = null; _exists = false; _path = null; _index = -1; _wantKey = null; _barWas.Clear(); _sentItems = _sentDefaults = null; _epoch++; NoteHold(false); }
        SayHold();
        DropMissed();
    }

    // `previous` at the session's first item has nothing before it (the player's `can_prev` false — it counts a switch still on its
    // way, so a `next` then a `previous` a moment later is not a no-op): the keybind must not lift a user pause
    // (PlayerHelper resumes first) for a switch that cannot happen. False when it can't tell.
    public bool PrevIsNoOp()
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

    // ---- keep ("keep playing this one" — `liascape toggle-loop-current`) -----------------------------------------------
    // The program's `keep` prop: no rotation away from the current item (it loops) until lifted. It lives in the player
    // (program.json — a player restart keeps it; a backend restart never touches it: Props/Reapply don't carry it); a
    // Play of a playlist (LoadNow) lifts it. Toggled ESSENTIAL (ordered after any switch queued before the keybind) and
    // waited for: null = no rotation to hold (no prog:main) or no answer, else the new value.
    public bool? ToggleKeep()
    {
        var t = LiascapePlayerMedia.QueueEssential<bool?>(() =>
        {
            var client = C;
            if (!client.SocketExists) return null;
            if (Get(client, "keep") is not { } have) return null; // no_such_node (no rotation) or no answer
            bool want = have.ValueKind != JsonValueKind.True;
            if (!SetProp(client, "keep", want)) { _keepUnsure = true; return null; }
            lock (_lock) NoteHold(want);
            SayHold();
            LiascapePlayerClient.Log($"program: keep {(want ? "on — the rotation holds" : "off — the rotation resumes")} ({Path.GetFileName(CurrentPath ?? "")})");
            return want;
        });
        return t.Wait(5000) ? t.Result : null;
    }

    // Whether it holds what plays: the screens' view has it for each place (ScreensView.AllLooping, ScreenView.Looping), the one
    // place a page reads it. Guards: probe-screens screens:status:loop*, matrix cli:loopEnds
    // No I/O: a view made while a Play loads must not seed the mirror from before it.
    public bool Looping { get { lock (_lock) return Holds; } }

    // (under `_lock`)
    private bool Holds => _exists && _keep && _loading == 0;
    private void NoteHold(bool keep) { _keep = keep; _keepN++; }

    // Every page is told when it changed (WS `screens-changed`), whatever set or ended it. Off this thread: callers hold locks
    private void SayHold()
    {
        lock (_lock)
        {
            if (_said == Holds) return;
            _said = Holds;
        }
        if (LiascapePlayerScreens.OnChanged != null) _ = Task.Run(LiascapePlayerScreens.Announce);
    }

    // The player's own word: what another process did to it, or a request of ours whose answer never came
    internal void ReadHold()
    {
        if (!IsActive) return;
        lock (_holdRead) // Guard: player-selftest HoldReadAssertions
        {
            int n; lock (_lock) n = _keepN;
            if (Get(C, "keep") is not { } keep) return;
            _keepUnsure = false;
            lock (_lock) if (n == _keepN && _loading == 0) _keep = keep.ValueKind == JsonValueKind.True;
        }
        SayHold();
    }

    // ---- user switches (thin verbs; essential — a keybind's intent) -------------------------------------------
    // A pause stays as the caller left it (PlayerHelper.ResumeForRotation): in a pause the player plays the
    // switch's transition on the still frames and B stays paused on its first frame.
    public void Next() => Verb("next");
    public void Prev() => Verb("prev");
    public void Random() => Verb("random");

    private void Verb(string verb) => LiascapePlayerMedia.QueueEssential(() =>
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
    // remaining, an edit never resets the play time — recipes/program configure). A settings or bar save: ApplyChange.

    // What a save changes for the rotation of one bar: from the globals `wasG` and the bar `was` to `g` and `now`. The bar's
    // own values count under its override, else the globals; the transition's method and `while_parked` have no
    // per-playlist value, so they change for every bar. Guard: player-selftest ProgramChangeAssertions
    internal readonly record struct Change(bool Limits, bool Rotation, bool Transition, bool Start, bool Parked)
    {
        public bool Any => Limits || Rotation || Transition || Start || Parked;
    }

    internal static Change ChangeOf(AppSettings wasG, PlaylistSettings? was, AppSettings g, PlaylistSettings? now)
    {
        var a = PlayerHelper.EffectiveRotation(wasG, was);
        var b = PlayerHelper.EffectiveRotation(g, now);
        return new(
            Limits: (a.Max, a.SeparateScenes, a.ScenesAfter) != (b.Max, b.SeparateScenes, b.ScenesAfter),
            Rotation: (a.Interval, a.Advance) != (b.Interval, b.Advance),
            Transition: wasG.TransitionMethod != g.TransitionMethod
                || !TransitionService.SameConfig(TransitionService.Effective(wasG, was), TransitionService.Effective(g, now)),
            Start: PlayerHelper.EffectiveStart(wasG, was) != PlayerHelper.EffectiveStart(g, now),
            Parked: wasG.RotateWhileParked != g.RotateWhileParked);
    }

    // That change to this program, live and without a replay: only what changed is sent.
    internal void ApplyChange(AppSettings wasG, PlaylistSettings? was, AppSettings g, PlaylistSettings? now)
    {
        var c = ChangeOf(wasG, was, g, now);
        var rot = PlayerHelper.EffectiveRotation(g, now);
        if (c.Limits) SetLimits(rot.Max, rot.SeparateScenes, rot.ScenesAfter);
        if (c.Rotation) SetRotation(rot.Interval, rot.Advance);
        if (c.Transition) SetTransition();
        if (c.Start) SetStartMode(PlayerHelper.EffectiveStart(g, now));
        if (c.Parked) SetWhileParked(g.RotateWhileParked);
    }

    private void SetRotation(int intervalSeconds, bool advance)
    {
        string mode = advance ? "on_end" : "timer"; long ms = Ms(intervalSeconds);
        Update(m => m with { Mode = mode, IntervalMs = ms });
        SetProps($"{Id}:rotation", [("mode", mode), ("interval_ms", (double)ms)]);
    }

    private void SetLimits(int maxSeconds, bool separate, int scenesAfterSeconds)
    {
        long max = Ms(maxSeconds), after = Ms(scenesAfterSeconds);
        Update(m => m with { MaxMs = max, SeparateScenes = separate, ScenesAfterMs = after });
        SetProps($"{Id}:limits", [("max_ms", (double)max), ("separate_scenes", separate), ("scenes_after_ms", (double)after)]);
    }

    // The effective transition of the playing playlist (its own under its override, else the globals) + the method. The player
    // re-arms a switch already armed for A's end with it, to the same B.
    private void SetTransition()
    {
        var t = TransitionMap(SettingsService.Load(), PlaylistService.LoadState(Target)?.Settings);
        Update(m => m with { Transition = t });
        SetProps($"{Id}:transition", [("transition", t)]);
    }

    public void SetOrder(bool shuffle)
    {
        string order = shuffle ? "shuffle" : "sequential";
        Update(m => m with { Order = order });
        SetProps($"{Id}:order", [("order", order)]);
    }

    // "When the playlist starts again" — read at the next start only, never jumps the current play.
    private void SetStartMode(string mode)
    {
        string sm = AppSettings.PlaylistStartMode(mode);
        Update(m => m with { StartMode = sm });
        SetProps($"{Id}:start", [("start_mode", sm)]);
    }

    // "When no monitor shows the wallpaper" — live: both clocks keep counting (rotate) or stop until an output returns (hold).
    private void SetWhileParked(bool rotate)
    {
        string wp = rotate ? "rotate" : "hold";
        Update(m => m with { WhileParked = wp });
        SetProps($"{Id}:parked", [("while_parked", wp)]);
    }

    // The playlist bar changed (a reorder, an add/remove, a trash/undo, another playlist loaded into it): the items,
    // rebuilt from the paths + the skip flags. `key` (the bar's playlist identity) changing → sent first (SetKey), so the
    // player keeps the old playlist's resume point (§ Playlist start).
    public void SetItems(IReadOnlyList<string> paths, string? key = null)
    {
        lock (_lock)
        {
            _paths = ItemPaths(paths);
            // the newest key asked for, even the one that plays: B's then A's again before the push must leave A's
            if (key != null) _wantKey = key;
        }
        PushItems();
    }

    // The bar goes from `was` to `now` (every save of it, before it is sent): what it was is kept while the player may still
    // hold it, restarting, not met yet, or crashed before it wrote the edit down. Nothing with a player whose `state` said it
    // has no such rotation. `wasKey`: the key `was` is under now, its name having moved (MovePoint).
    internal void BarEdited(CustomPlaylist was, CustomPlaylist now, string? wasKey = null)
    {
        string key = wasKey ?? KeyOf(was.Name, Target);
        if (key == KeyOf(now.Name, Target) && was.VideoPaths.SequenceEqual(now.VideoPaths)) return;
        var client = C;
        bool runs = client.SocketExists;
        var kept = MissedEdits.Of(Target);
        lock (_lock)
        {
            if (_model == null && runs && SeededFor(client) && !_exists) return;
            TakeUp(kept);
            _barWas.Add(new(key, MissedEdits.ListId(ItemPaths(was.VideoPaths))));
            (_barWasTaken, _barWas) = MissedEdits.Merge(null, new(_barWasTaken, _barWas));
            _barWasUntil = long.MaxValue;
            runs = runs && SeededFor(client) && client.EventsLive && !client.IsStalled;
        }
        // nobody to take it: written down now, the app may close before anybody is. A player that is there gets it with the
        // push that follows, which writes it down when it fails (PushItemsNow)
        if (!runs) KeepMissed();
    }

    // What this process remembers, less what lapsed, with what was written down by another. Under `_lock`.
    private void TakeUp(MissedEdits.Waiting? kept)
    {
        if (Environment.TickCount64 > _barWasUntil) _barWas.Clear();
        _barWasTaken = Math.Min(_barWasTaken, _barWas.Count); // cleared since
        if (kept == null || kept.Was.All(_barWas.Contains)) return;
        (_barWasTaken, _barWas) = MissedEdits.Merge(kept, new(_barWasTaken, _barWas));
        _barWasUntil = long.MaxValue; // whether the player has them is seen next
    }

    // The bars before the edits that wait, for whichever process meets the player (MissedEdits). `_keeping` around both: a
    // Play's DropMissed is never followed by a write of what it dropped. Not under `_lock` (file I/O).
    private readonly object _keeping = new();
    private void KeepMissed()
    {
        lock (_keeping)
        {
            MissedEdits.Waiting mine;
            lock (_lock)
            {
                if (_barWas.Count == 0 || _barWasUntil != long.MaxValue) return;
                mine = new(_barWasTaken, [.. _barWas]);
            }
            MissedEdits.Keep(Target, mine);
        }
    }
    private void DropMissed(IReadOnlyCollection<MissedEdits.Before>? known = null) { lock (_keeping) MissedEdits.Drop(Target, known); }

    // An edit made while the player was away, by an app gone since: for a process that sends nothing else (`liascape restore`)
    internal void PushMissed() { if (MissedEdits.Of(Target) != null) PushItems(); }

    // An edit of the bar the player missed becomes the next push, when its rotation is that bar's: it holds exactly the items
    // the bar had before, under the bar's key then or now (a rename reached it). Any other rotation (a session replayed,
    // another playlist) keeps its own items.
    private void TakeMissed(LiascapePlayerClient client)
    {
        List<string>? holds;
        var kept = MissedEdits.Of(Target);
        lock (_lock)
        {
            holds = _paths;
            if (_model != null || _wantKey != null || holds == null) return;
            TakeUp(kept);
            if (_barWas.Count == 0) return;
        }
        if (Get(client, "key") is not { ValueKind: JsonValueKind.String } k) return; // no answer: the next pass
        var held = k.GetString();
        var bar = PlaylistService.LoadState(Target);
        string? now = bar == null ? null : KeyOf(bar.Name, Target);
        MissedEdits.Before[] over;
        bool emptied = false;
        lock (_lock)
        {
            if (_model != null || _wantKey != null || !ReferenceEquals(_paths, holds)) return; // edited again: that push has it
            if (bar?.VideoPaths is not { Count: > 0 } list) emptied = true; // the rotation plays on
            else
            {
                var paths = ItemPaths(list);
                if (held == now && holds.SequenceEqual(paths)) { OnPlayer(); return; } // it has the edit already
                var id = MissedEdits.ListId(holds);
                if (_barWas.Any(w => (w.Key == held || held == now) && w.List == id))
                {
                    _paths = paths; _wantKey = now; _key = held;
                    _barWasUntil = long.MaxValue; // one that lost it again gets the whole time again
                    return;
                }
            }
            over = [.. _barWas];
            _barWas.Clear();
        }
        DropMissed(over);
        if (!emptied) LiascapePlayerClient.Log($"program: {Id} isn't the playlist the bar was edited from — it keeps its items");
    }

    // The bar's last edit is on the player: what it was is kept a little longer, since a crash before the player's snapshot is
    // written (250 ms after a change, seconds on a busy disk) brings it back. What was written down goes when the player still
    // has the edit after that; an app closed sooner leaves it to the next one, which sees the same. Under `_lock`.
    private const int LapseMs = 15_000;
    private void OnPlayer()
    {
        _barWasTaken = _barWas.Count;
        if (_barWasUntil != long.MaxValue) return;
        _barWasUntil = Environment.TickCount64 + LapseMs;
        if (_barWas.Count > 0 && MissedEdits.Any)
            _ = Task.Delay(LapseMs + 100).ContinueWith(_ => LiascapePlayerMedia.QueueSet($"{Id}:missed", DropTaken));
    }

    private void DropTaken()
    {
        if (MissedEdits.Of(Target) is not { } kept) return;
        lock (_lock) if (Environment.TickCount64 <= _barWasUntil) return; // edited or lost since
        var client = C;
        if (!client.SocketExists || PlaylistService.LoadState(Target) is not { VideoPaths: { } list } bar) return;
        if (Get(client, "key") is { ValueKind: JsonValueKind.String } k && k.GetString() == KeyOf(bar.Name, Target)
            && Get(client, "items") is { ValueKind: JsonValueKind.Array } items
            && items.EnumerateArray().Select(i => Str(i, "path")).SequenceEqual(ItemPaths(list)))
            DropMissed(kept.Was);
    }

    private static List<string> ItemPaths(IEnumerable<string> paths) => paths.Where(x => !string.IsNullOrEmpty(x)).Distinct().ToList();

    // An item's own values changed (an override, a loudness landed, scene props, a crash mark, a whitelist): its
    // props in the items → the next B of it. Coalesced with every other items push (one rebuild covers them all).
    public void PushItem(string path)
    {
        lock (_lock)
            if (_paths != null ? !_paths.Any(x => SamePath(x, path)) : !Unseeded()) return; // unseeded: PushItemsNow reads them
        PushItems();
    }

    public void PushItems()
    {
        lock (_lock) if (!_exists && _model == null && !Unseeded()) return;
        LiascapePlayerMedia.QueueSet($"{Id}:items", PushItemsNow);
    }

    // The mirror isn't seeded for this player process yet — a one-shot CLI (`liascape volume up` with the app
    // closed) has asked nothing before its push. The push is queued anyway; on the queue's worker it seeds the mirror
    // first (EnsureSynced) and drops out when the player has no program. Under `_lock`.
    private bool Unseeded() => !SeededFor(C);
    private bool SeededFor(LiascapePlayerClient c) => _known && _gen == c.Generation && ReferenceEquals(_genOf, c);

    private void PushItemsNow() { if (!SendItems()) KeepMissed(); }

    // → false: the player didn't get them
    private bool SendItems()
    {
        LiascapePlayerProgram.EndReplaced(); // a playlist about to end takes no edit
        EnsureSynced();
        var client = C;
        List<string>? paths; string? wantKey;
        lock (_lock) { if (!_exists) return SeededFor(client); paths = _paths; wantKey = _wantKey; }
        if (!client.SocketExists) return false;
        if (paths == null)
        {
            // a program this backend didn't load (it restarted): its own items
            if (Get(client, "items") is not { ValueKind: JsonValueKind.Array } cur) return false;
            paths = cur.EnumerateArray().Select(i => Str(i, "path")).Where(x => x.Length > 0).ToList();
            lock (_lock) _paths ??= paths;
        }
        TakeMissed(client);
        lock (_lock) { if (_paths == null) return true; paths = _paths; wantKey = _wantKey; }
        // built before the key goes out: the items follow it at once, so no switch comes between the two (its item would be
        // the old playlist's under the new one's key)
        var items = BuildItems(paths, SettingsService.Load(), null, Target);
        if (wantKey != null)
        {
            string? key;
            lock (_lock) key = _key;
            if (wantKey == key) lock (_lock) { if (_wantKey == wantKey) _wantKey = null; }
            else if (SetKey(client, wantKey, items))
                lock (_lock) { _key = wantKey; if (_wantKey == wantKey) _wantKey = null; if (_model != null) _model = _model with { Key = wantKey }; }
            // refused or unanswered: the items wait with it (under the old key they would take that playlist's resume
            // point); the next push or the reapply sends both
            else return false;
        }
        var json = J(ItemsJson(items));
        JsonElement? sent;
        lock (_lock) sent = _sentItems;
        sent ??= Get(client, "items"); // a player not sent any yet: what it holds
        if (!(sent is { } prev && LiascapePlayerMedia.JsonSame(prev, json)))
        {
            if (items.Count == 0) return true; // an empty bar: the rotation keeps its items (a playlist emptied plays on, as today)
            if (!SetProp(client, "items", ItemsJson(items))) return false;
            lock (_lock) { _sentItems = json; if (_model != null) _model = _model with { Items = items }; }
        }
        if (wantKey != null) lock (_lock) if (ReferenceEquals(_paths, paths)) OnPlayer();
        return true;
    }

    // A new key for the bar whose list is now `items`. The list the player has already: the same playlist under another name
    // (the bar saved as one, its playlist deleted, that delete's Undo), so what plays goes on as it and its next resume point
    // is that name's (`program.rekey {id, key}`). Any other list: another playlist loaded into the bar, the player keeps the
    // old one's place under the old key and puts none under the new one until an item of it starts (`set key`). Compared with
    // the player's own list: a player restored from before the change, or loaded by an earlier backend, is told right too.
    // Guards: adapter IT § "a renamed playlist's resume point", player-selftest ProgramCommandAssertions
    private bool SetKey(LiascapePlayerClient client, string key, List<Item> items)
    {
        if (Get(client, "items") is { ValueKind: JsonValueKind.Array } have
            && have.EnumerateArray().Select(i => Str(i, "path")).SequenceEqual(items.Select(i => i.Path)))
            try
            {
                client.Call("program.rekey", new Dictionary<string, object?> { ["id"] = Id, ["key"] = key }, LiascapePlayerClient.QuickMs);
                return true;
            }
            catch (LiascapePlayerException e) when (e.Code != "timeout") // an older player: the key alone, so the items still go
            {
                LiascapePlayerClient.Log($"program: {key} not taken as a new name — {e}");
            }
            catch (LiascapePlayerException e)
            {
                LiascapePlayerClient.Log($"program: set key failed — {e}");
                return false;
            }
        return SetProp(client, "key", key);
    }

    // The globals changed (/settings, the volume key, the mute): the next B's defaults.
    public void PushDefaults()
    {
        lock (_lock) if (!_exists && _model == null && !Unseeded()) return;
        LiascapePlayerMedia.QueueSet($"{Id}:defaults", () =>
        {
            EnsureSynced();
            var client = C;
            lock (_lock) if (!_exists) return;
            if (!client.SocketExists) return;
            var d = LiascapePlayerMedia.DesiredGlobal(SettingsService.Load(), Target);
            var json = J(d);
            JsonElement? sent;
            lock (_lock) sent = _sentDefaults;
            sent ??= Get(client, "defaults");
            if (sent is { } prev && LiascapePlayerMedia.JsonSame(prev, json)) return;
            if (SetProp(client, "defaults", d))
                lock (_lock) { _sentDefaults = json; if (_model != null) _model = _model with { Defaults = d }; }
        });
    }

    private void Update(Func<Spec, Spec> f)
    {
        lock (_lock) if (_model != null) _model = f(_model);
    }

    private void SetProps(string key, List<(string prop, object? value)> props)
    {
        lock (_lock) if (!_exists && _model == null) return;
        LiascapePlayerMedia.QueueSet(key, () =>
        {
            EnsureSynced();
            var client = C;
            lock (_lock) if (!_exists) return;
            if (!client.SocketExists) return;
            foreach (var (prop, value) in props) SetProp(client, prop, value);
        });
    }

    // ---- the playlist settings as they are saved ------------------------------------------------------------------
    // What this bar's rotation runs on now: its own values under its override, else the globals (its order is always its own)
    private static Spec AsSaved(Spec m, AppSettings s, PlaylistSettings? bar)
    {
        var rot = PlayerHelper.EffectiveRotation(s, bar);
        return m with
        {
            Order = bar == null ? m.Order : bar.Order == PlaylistOrder.Shuffle ? "shuffle" : "sequential",
            Mode = rot.Advance ? "on_end" : "timer", IntervalMs = Ms(rot.Interval),
            MaxMs = Ms(rot.Max), SeparateScenes = rot.SeparateScenes, ScenesAfterMs = Ms(rot.ScenesAfter),
            Transition = TransitionMap(s, bar),
            StartMode = AppSettings.PlaylistStartMode(PlayerHelper.EffectiveStart(s, bar)), WhileParked = WhileParkedOf(s),
        };
    }

    // What is saved compared with what the player holds, only a difference sent: for a save whose own before and after don't
    // show it (one the player missed, two at once). On the queue's worker, read when it runs, so the last save wins; every set
    // is a live edit to the player (no switch, the countdown goes on), and no pause or `keep` is in it. The playlist
    // settings, and with `whole` what the next wallpapers start with (`defaults`, each item's own values) and an edit of the
    // bar's list the player missed (TakeMissed). A player without this program, or no answer: nothing.
    // Guards: player-selftest RestartedSettingsAssertions, adapter IT § "screens: playlist settings saved while the player
    // restarts"
    private void Reconcile(bool whole)
    {
        var client = C;
        if (!client.SocketExists) return;
        LiascapePlayerProgram.EndReplaced();
        if (whole) SendMoves(client); // the program under its playlist's name before its key is compared
        EnsureSynced();
        bool gone = false;
        lock (_lock) if (!_exists) { gone = SeededFor(client); if (gone) _barWas.Clear(); else return; }
        if (gone) { DropMissed(); return; } // no rotation left to take them
        // a screen that isn't connected has no level to read (LevelFor): its values wait for its replug, whose sync pushes them
        bool values = whole && (Target == "all" ? LiascapePlayerScreens.Connected.Count > 0 : LiascapePlayerScreens.Connected.ContainsKey(Target));
        var s = SettingsService.Load();
        var bar = PlaylistService.LoadState(Target)?.Settings;
        Update(m => AsSaved(m, s, bar));
        var want = AsSaved(new Spec([], values ? LiascapePlayerMedia.DesiredGlobal(s, Target) : new(), "", "", 0, 0, false, 0, new(), "", "", ""), s, bar);
        bool mute = false; // the player holds another mute than the user's
        if (values)
        {
            if (Get(client, "defaults") is not { ValueKind: JsonValueKind.Object } held) return; // no answer
            bool has = held.TryGetProperty("gain.mute", out var was);
            // the user's mute alone: silent only for this app's own auto-mute (AudioMonitor), it stays as held, and the end of
            // that auto-mute sends it. The player's auto-mute and a screen's mute are gain slots of their own.
            if (PlayerHelper.IsMuted && !PlayerHelper.IsUserMuted) { if (has) want.Defaults["gain.mute"] = was; else want.Defaults.Remove("gain.mute"); }
            else mute = !has || !LiascapePlayerMedia.JsonSame(was, J(want.Defaults["gain.mute"]));
        }
        var sent = new List<string>();
        foreach (var (prop, value) in Props(want))
        {
            if (prop is "key" or "items" || (prop == "defaults" && !values) || value is "") continue; // "": no bar saved, its order isn't known
            if (Get(client, prop) is { } have && !LiascapePlayerMedia.JsonSame(have, J(value)) && SetProp(client, prop, value)) sent.Add(prop);
        }
        // a next wallpaper made ready between the reapply of the live ones and this still has the old mute: it would start
        // audible though the user muted, or stay silent
        if (mute) LiascapePlayerMedia.SyncMute();
        if (values && Get(client, "items") is { ValueKind: JsonValueKind.Array } items)
        {
            lock (_lock) { _sentItems = items; _sentDefaults = null; } // the next push compares with what it holds then
            PushItemsNow();
            lock (_lock) if (_sentItems is { } now && !LiascapePlayerMedia.JsonSame(now, items)) sent.Add("items");
        }
        if (whole || sent.Count > 0)
            LiascapePlayerClient.Log($"program: {Id} compared with what is saved (player process {client.Generation}) — {(sent.Count > 0 ? "sent " + string.Join(", ", sent) : "nothing differs")}");
    }

    internal void ReconcileSettings() => LiascapePlayerMedia.QueueSet($"{Id}:settings", () => Reconcile(whole: false));

    // On the queue's worker, the first player this backend meets (LiascapePlayerProgram.FirstMet): saves made before went to
    // nobody. A program it loaded itself has them.
    internal void ReconcileUnloaded()
    {
        lock (_lock) if (_model != null) return;
        Reconcile(whole: true);
    }

    // ---- reapply after a restart / stall ------------------------------------------------------------------------
    // A new player process or the stall breaker closing: our model back on the player. Absent (a restart without its
    // snapshot — the supervisor's 4th restart in a minute) → loaded again at the item it was on; present → each prop
    // that differs from the model (with its settings, items + defaults recomputed now) is set. No model (this backend
    // didn't load the program) → the player's own program stands, on what is saved now (Reconcile): a save made while it
    // restarted reached nobody.
    public void Reapply() => LiascapePlayerMedia.QueueSet($"{Id}:reapply", () => { ReapplyNow(); EnsureSynced(); if (_keepUnsure) ReadHold(); });

    // the self-test's hook between ReapplyNow's read of the model and its rebuild (an End landing in that gap)
    internal static Action<PlayerProgram>? AfterReapplyRead;

    private void ReapplyNow()
    {
        var client = C;
        Spec? model; string? path, wantKey; List<string>? paths; int epoch;
        lock (_lock) { model = _model; path = _path; paths = _paths; wantKey = _wantKey; epoch = _epoch; }
        if (model == null) { Reconcile(whole: true); return; }
        if (!client.SocketExists) return;
        SendMoves(client); // the restored program under its playlist's name before its key is compared
        AfterReapplyRead?.Invoke(this);
        // an End (or a new Play) meanwhile: this pass is over, an ended rotation never comes back. A live edit meanwhile (the
        // order, the rotation…) replaced the model too: rebuilt from that one, so the rotation comes back with the edit
        while (true)
        {
            var read = model;
            var s = SettingsService.Load();
            var defaults = LiascapePlayerMedia.DesiredGlobal(s, Target);
            // the key a refused push left waiting goes with its items, never the old playlist's with the new one's items
            // Guard: player-selftest ProgramCommandAssertions
            model = AsSaved(read, s, PlaylistService.LoadState(Target)?.Settings) with
            {
                Key = wantKey ?? read.Key, Defaults = defaults,
                Items = BuildItems(paths ?? read.Items.Select(i => i.Path).ToList(), s, defaults, Target),
            };
            lock (_lock)
            {
                if (_epoch != epoch || _model == null) return;
                if (ReferenceEquals(_model, read) && _wantKey == wantKey && ReferenceEquals(_paths, paths)) { _model = model; break; }
                model = _model; path = _path; paths = _paths; wantKey = _wantKey;
            }
        }
        var has = Exists(client, LiascapePlayerClient.QuickMs);
        if (has == null) return; // no answer: the breaker closing runs this again
        if (has == false)
        {
            int at = path != null ? model.Items.FindIndex(i => SamePath(i.Path, path)) : -1;
            LiascapePlayerClient.Log($"program: liascape-player has no rotation any more (restarted without its snapshot) — loading it again"
                + (at >= 0 ? $" at {Path.GetFileName(path)}" : " from the start"));
            if (LoadNow(model, at >= 0 ? "index" : "start", Math.Max(0, at), unpause: false, out _) == null) { KeyTaken(model.Key); Reapplied(); }
            return;
        }
        // a bar's edit this app took while the player was away is on it now, with the rest (`paths`: none came since)
        void Reapplied() { lock (_lock) if (_wantKey == null && ReferenceEquals(_paths, paths)) OnPlayer(); }
        int sent = 0; bool all = true;
        foreach (var (prop, value) in Props(model))
        {
            var want = J(value);
            if (Get(client, prop) is { } have && LiascapePlayerMedia.JsonSame(have, want)) { if (prop == "key") KeyTaken(model.Key); continue; }
            if (prop == "key" ? SetKey(client, model.Key, model.Items) : SetProp(client, prop, value)) { sent++; if (prop == "key") KeyTaken(model.Key); }
            else if (prop == "key") { LiascapePlayerClient.Log("program: the reapply's key wasn't taken — its other props wait for the next one"); return; }
            else if (prop == "items") all = false;
        }
        lock (_lock) { _sentItems = J(ItemsJson(model.Items)); _sentDefaults = J(model.Defaults); }
        if (all) Reapplied();
        if (sent > 0) LiascapePlayerClient.Log($"program: re-applied {sent} rotation setting(s) (R81)");
    }

    // The playlist keyed `from` is keyed `to` from now on (LiascapePlayerProgram.MovePoint, before the player is told): what a
    // player that lost the program is loaded with, and a key not sent yet. The key last sent is unknown until the player has
    // the move (and stays `from` on one too old for it), so the next push of a key always sends it: a new playlist saved
    // under `from` and loaded into the bar meanwhile would else pass for the one that plays.
    // Guard: player-selftest PlaylistMoveAssertions
    internal void Rekeyed(string from, string to)
    {
        lock (_lock)
        {
            if (_model?.Key == from) _model = _model with { Key = to };
            if (_wantKey == from) _wantKey = to;
            if (_key == from) _key = null;
            for (int i = 0; i < _barWas.Count; i++) if (_barWas[i].Key == from) _barWas[i] = _barWas[i] with { Key = to };
        }
    }

    // the player has this key: no push waits for it any more
    private void KeyTaken(string key)
    {
        lock (_lock) { _key = key; if (_wantKey == key) _wantKey = null; }
    }

    private bool SamePath(string a, string b)
    {
        if (a == b) return true;
        try { return Path.GetFullPath(a).TrimEnd('/') == Path.GetFullPath(b).TrimEnd('/'); } catch { return false; }
    }
}
