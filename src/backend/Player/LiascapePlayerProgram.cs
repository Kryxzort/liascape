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
// a timed or advance-on-end one, Play All with more than one item — is ONE player program, `prog:main` on `outs:all`
// (a screen of its own plays its own, `prog:<id>`: PlayerProgram.For):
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
// player's program as it is, but for what is saved differently since (`PlayerProgram.Reconcile`).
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
        string? key = null, string target = "all", ScreensFile? screens = null)
    {
        var rot = PlayerHelper.EffectiveRotation(s, p);
        var defaults = LiascapePlayerMedia.DesiredGlobal(s, target);
        return new Spec(BuildItems(paths, s, defaults, target, screens), defaults, shuffle ? "shuffle" : "sequential", advance ? "on_end" : "timer",
            Ms(intervalSeconds), Ms(rot.Max), rot.SeparateScenes, Ms(rot.ScenesAfter), TransitionMap(s, p),
            key ?? KeyOf(PlaylistService.LoadState(target)?.Name, target), PlayerHelper.EffectiveStart(s, p), WhileParkedOf(s));
    }

    // "When no monitor shows the wallpaper" (Expert, O2): RotateWhileParked → the program's `while_parked`.
    public static string WhileParkedOf(AppSettings s) => s.RotateWhileParked ? "rotate" : "hold";

    // The playlist's identity (§ Playlist start): `name:<saved name>` for a loaded/saved playlist, else `bar` (All's bar) or
    // `bar:<screen id>` (a screen's own bar). The name is its file's: the bar keeps "a/b" as it was typed, the list and a
    // rename know that playlist as "ab". It is the same on every screen, so one move renames it for all of them: the player
    // keeps each program's own point under it.
    public static string KeyOf(string? playlistName, string target = "all") =>
        !string.IsNullOrWhiteSpace(playlistName) ? "name:" + PlaylistService.SavedAs(playlistName) : target == "all" ? "bar" : "bar:" + target;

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

    // `target`: the program's screen ("all" or its id) — its screen level, and its scenes rule (a screen with scenes off,
    // or All while a follower has them off, skips every scene; pushed again on the change, ScreenOps.Patch). `screens`: the screens as the load leaves them, when it
    // changes who follows All (a Play on All); null = as they are saved
    public static List<Item> BuildItems(IReadOnlyList<string> paths, AppSettings s, Dictionary<string, object?>? defaults = null, string target = "all",
        ScreensFile? screens = null)
    {
        defaults ??= LiascapePlayerMedia.DesiredGlobal(s, target);
        // asked only for a scene item (a video's skip never depends on it): with no player answering it runs
        // `liascape-player scene-check`, ~55 ms in front of a videos-only playlist's load
        var scenesOk = new Lazy<bool>(() => PlayerStatus.ScenesPlayable(s));
        var screenBlocks = new Lazy<bool>(() => ScreenRules.SceneRefusal(target, true, screens ?? ScreensService.Load(),
            LiascapePlayerScreens.ConnectedIds) != null);
        // each item's fields read its index entry ~4 times: one read of each index for the whole list (LibraryStore.ReadScope)
        using var reads = LibraryStore.ReadScope();
        // DesiredItem kicks a loudness measure for an unmeasured video (normalization on): the program measures nothing
        var level = LiascapePlayerMedia.LevelFor(target); // once for the whole list (it reads screens.json)
        var items = BuildItems(paths, defaults, path => LiascapePlayerMedia.DesiredItem(path, s, level),
            path => PlayerHelper.IsScenePath(path) ? PlayerHelper.SkippedForRotation(path, scenesOk.Value) || screenBlocks.Value
                : LibraryService.IsIncompleteWorkshopItem(path)); // a video Steam left empty is skipped too
        return PassOver(items, PlayerHelper.FileAway);
    }

    // A watched folder's item whose file is away is skipped: the player would try it, fail and never try again, its drive back
    // or not (a failed path stays one until the items change). With nothing else to play none is skipped: the player's own slow
    // retries start one once the drive is there. Guard: player-selftest FileAwayAssertions
    internal static List<Item> PassOver(List<Item> items, Func<string, bool> away)
    {
        var gone = items.Select(i => !i.Skip && away(i.Path)).ToList();
        return items.Where((i, n) => !i.Skip && !gone[n]).Any() ? items.Select((i, n) => gone[n] ? i with { Skip = true } : i).ToList() : items;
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

    internal static long Ms(int seconds) => Math.Max(0, (long)seconds) * 1000;

    internal static JsonElement J(object? v) => JsonSerializer.SerializeToElement(v);
    internal static bool SameValue(object? a, object? b) => LiascapePlayerMedia.JsonSame(J(a), J(b));

    // The program node's settable props for `spec` (`key` first: a new key keeps the old playlist's resume point — the
    // player puts it when the key changes, before the items do).
    internal static List<(string prop, object? value)> Props(Spec spec) =>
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

    internal static List<Dictionary<string, object?>> ItemsJson(IEnumerable<Item> items) =>
        items.Select(i => new Dictionary<string, object?> { ["path"] = i.Path, ["props"] = i.Props, ["skip"] = i.Skip }).ToList();

    // ---- All's rotation (`prog:main`): every caller of it goes through these (PlayerProgram.All) ----------------
    private static PlayerProgram A => PlayerProgram.All;
    public static bool IsActive => A.IsActive;
    internal static bool Owns => A.Owns;
    public static string? CurrentPath => A.CurrentPath;
    public static IReadOnlyList<string>? Paths => A.Paths;
    public static int CurrentIndex => A.CurrentIndex;
    public static void Startup()
    {
        A.Startup();
        Serving = true;
        if (LiascapePlayerMedia.C is { Generation: > 0 } c) FirstMet(c); // met already: a save the last app made may have missed it
    }

    // `serve` runs in this process: the first player it meets gets what was saved before (a one-shot CLI run saves nothing a
    // player it meets could miss)
    internal static bool Serving { get; set; }

    // The first player process this client meets (a later one is a restart: OnRestarted), after its screens are known: whose
    // values each program takes, and which programs there are (PlayerProgram.Meet).
    internal static void FirstMet(LiascapePlayerClient client)
    {
        if (!Serving) return;
        LiascapePlayerMedia.QueueEssential(() =>
        {
            EndReplaced();
            LiascapePlayerScreens.SyncNow(client);
            LiascapePlayerMedia.SyncLive(); // the player's own settings and what plays, as a restart's reapply does
            foreach (var p in PlayerProgram.Known) p.ReconcileUnloaded();
        });
    }
    public static Task<string?> Load(Spec spec, string from, int index, bool keepPause) => A.Load(spec, from, index, keepPause);
    public static void End() => A.End();
    internal static void RetryLostDestroy() { foreach (var p in PlayerProgram.Known) p.RetryLostDestroy(); }

    // ---- a playlist the player brought back though a wallpaper was picked in its place ---------------------------------
    // Picked while no player could be started (or just before a crash its snapshot missed), it reached no player; the app it
    // was picked in may be closed since (PlayerProgram._destroyLost goes with it), so the saved session decides
    // (PlayerProgram.Replaced). On the queue's worker, once per player process, before anything steps or counts the playlist or
    // sends it an edit (every compare and items push asks first): it ends, and the pick goes on screen unless it is there. A
    // player that didn't answer is asked again by the next caller. A one-shot run calls it only where it waits for it:
    // exiting between the end and the switch would leave what the playlist was at.
    // Guards: player-selftest ReplacedRotationAssertions, scripts/test-saved-playlists.sh § picked
    private static (LiascapePlayerClient Client, int Generation)? _checked;

    internal static void EndReplaced()
    {
        var client = LiascapePlayerMedia.C;
        bool Checked() => _checked is { } c && ReferenceEquals(c.Client, client) && c.Generation == client.Generation;
        if (!client.SocketExists || Checked()) return;
        JsonElement st;
        try { st = client.Call("state", null, LiascapePlayerClient.QuickMs); }
        catch (LiascapePlayerException e) { LiascapePlayerClient.Log($"program: no state to compare with the saved session — {e}"); return; }
        if (Checked()) return;
        _checked = (client, client.Generation);
        PlayerProgram.Meet(st);
        var picks = new Dictionary<string, string>(StringComparer.Ordinal);
        bool ended = false;
        if (st.TryGetProperty("programs", out var progs) && progs.ValueKind == JsonValueKind.Array)
            foreach (var pr in progs.EnumerateArray())
                if (PlayerProgram.OfEvent(pr)?.EndIfReplaced() is { } by)
                {
                    ended = true;
                    if (by.Pick != null) picks[by.Target] = by.Pick;
                }
        if (ended) LiascapePlayerMedia.PutBack(client, picks);
    }

    public static void Forget() { foreach (var p in PlayerProgram.Known) p.Forget(); MissedEdits.Drop(null); } // `stop` destroys every program, not only those met
    public static bool PrevIsNoOp() => A.PrevIsNoOp();
    public static bool? ToggleKeep() => A.ToggleKeep();
    internal static bool SwitchedOn(int generation) => A.SwitchedOn(generation);
    public static bool Kept() => A.Kept();
    public static void Next() => A.Next();
    public static void Prev() => A.Prev();
    public static void Random() => A.Random();
    public static void SetOrder(bool shuffle) => A.SetOrder(shuffle);
    public static void SetItems(IReadOnlyList<string> paths, string? key = null) => A.SetItems(paths, key);

    // An item's own values or the globals changed: every program that plays it gets them
    public static void PushItem(string path) { foreach (var p in PlayerProgram.Known) p.PushItem(path); }
    public static void PushItems() { foreach (var p in PlayerProgram.Known) p.PushItems(); }
    public static void PushDefaults() { foreach (var p in PlayerProgram.Known) p.PushDefaults(); }

    // a program event goes to the program it names
    internal static void OnEvent(string kind, JsonElement e) => PlayerProgram.OfEvent(e)?.OnEvent(kind, e);
    internal static void OnRestarted() { foreach (var p in PlayerProgram.Known) p.OnRestarted(); }
    public static void Reapply() { foreach (var p in PlayerProgram.Known) p.Reapply(); }

    // ---- a playlist's resume points follow its name ----------------------------------------------------------------
    // A saved playlist keyed `from` is keyed `to` from now on (AppOps: a rename, a delete that sets its points aside, that
    // delete's Undo), on every screen that plays or has played it: the player keeps a point per program under the one key.
    // Logged first (Helpers/PlaylistMoves.cs), then sent: a player that isn't running, is stalled, is too old for the verb or
    // crashes before it wrote the change gets the log again (SendMoves). Never fails the rename: at worst the playlist starts
    // from the top. The caller changes the bars' names after this, so the player meets the new key as the same playlist's.
    // Guards: adapter IT § "a renamed playlist's resume point", self-test PlaylistMoveAssertions
    public static void MovePoint(string from, string to)
    {
        if (from == to) return;
        try { PlaylistMoves.Add(from, to); }
        catch (Exception e) when (e is IOException or UnauthorizedAccessException)
        {
            LiascapePlayerClient.Log($"program: {from} → {to} not logged, its resume points stay behind — {e.Message}");
            return;
        }
        foreach (var p in PlayerProgram.Known) p.Rekeyed(from, to);
        MissedEdits.Rekey(from, to);
        LiascapePlayerMedia.QueueEssential(() =>
        {
            var client = LiascapePlayerClient.Shared;
            if (client.SocketExists) SendMoves(client);
        });
    }

    private static readonly object _movesLock = new();
    private static int? _movesPid;  // the player process that has the log up to `_movesSeq`
    private static long _movesSeq;

    // The whole log of moves to the player, in one request (it passes over those it applied before), unless this process has
    // them all. On the queue's worker, before anything that names a playlist: a program loaded as a new playlist of an old
    // name must not be there yet when that name's rename arrives.
    internal static void SendMoves(LiascapePlayerClient client)
    {
        var log = PlaylistMoves.Read();
        if (log.Count == 0) return;
        long last = log[^1].Seq;
        lock (_movesLock) if (_movesPid != null && _movesPid == client.PlayerPid && _movesSeq >= last) return;
        var moves = log.Select(m => new Dictionary<string, object?> { ["seq"] = m.Seq, ["from"] = m.From, ["to"] = m.To }).ToList();
        try
        {
            var res = client.Call("program.rekey", new Dictionary<string, object?> { ["moves"] = moves }, LiascapePlayerClient.QuickMs);
            if (res.TryGetProperty("applied", out var a) && a.ValueKind == JsonValueKind.Number && a.GetInt32() > 0)
                LiascapePlayerClient.Log($"program: {a.GetInt32()} playlist name change(s) sent, the last {log[^1].From} → {log[^1].To}");
        }
        catch (LiascapePlayerException e) when (e.Code == "no_such_verb") { last = long.MaxValue; } // an older player: the next one gets them
        catch (LiascapePlayerException e) { LiascapePlayerClient.Log($"program: playlist name changes not sent — {e}"); return; }
        lock (_movesLock) { _movesPid = client.PlayerPid; _movesSeq = last; }
    }
}
