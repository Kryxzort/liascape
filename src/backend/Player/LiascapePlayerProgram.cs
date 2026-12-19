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
        string? key = null, string target = "all")
    {
        var rot = PlayerHelper.EffectiveRotation(s, p);
        var defaults = LiascapePlayerMedia.DesiredGlobal(s, target);
        return new Spec(BuildItems(paths, s, defaults, target), defaults, shuffle ? "shuffle" : "sequential", advance ? "on_end" : "timer",
            Ms(intervalSeconds), Ms(rot.Max), rot.SeparateScenes, Ms(rot.ScenesAfter), TransitionMap(s, p),
            key ?? KeyOf(PlaylistService.LoadState(target)?.Name, target), PlayerHelper.EffectiveStart(s, p), WhileParkedOf(s));
    }

    // "When no monitor shows the wallpaper" (Expert, O2): RotateWhileParked → the program's `while_parked`.
    public static string WhileParkedOf(AppSettings s) => s.RotateWhileParked ? "rotate" : "hold";

    // The playlist's identity (§ Playlist start): `name:<saved name>` for a loaded/saved playlist, else `bar` (All's bar) or
    // `bar:<screen id>` (a screen's own bar).
    public static string KeyOf(string? playlistName, string target = "all") =>
        !string.IsNullOrWhiteSpace(playlistName) ? "name:" + playlistName.Trim() : target == "all" ? "bar" : "bar:" + target;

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
    // or All while a follower has them off, skips every scene; pushed again on the change, ScreenOps.Patch)
    public static List<Item> BuildItems(IReadOnlyList<string> paths, AppSettings s, Dictionary<string, object?>? defaults = null, string target = "all")
    {
        defaults ??= LiascapePlayerMedia.DesiredGlobal(s, target);
        // asked only for a scene item (a video's skip never depends on it): with no player answering it runs
        // `liascape-player scene-check`, ~55 ms in front of a videos-only playlist's load
        var scenesOk = new Lazy<bool>(() => PlayerStatus.ScenesPlayable(s));
        var screenBlocks = new Lazy<bool>(() => ScreenRules.SceneRefusal(target, true, ScreensService.Load(),
            LiascapePlayerScreens.Connected.Values.ToList()) != null);
        // each item's fields read its index entry ~4 times: one read of each index for the whole list (LibraryStore.ReadScope)
        using var reads = LibraryStore.ReadScope();
        // DesiredItem kicks a loudness measure for an unmeasured video (normalization on): the program measures nothing
        var level = LiascapePlayerMedia.LevelFor(target); // once for the whole list (it reads screens.json)
        return BuildItems(paths, defaults, path => LiascapePlayerMedia.DesiredItem(path, s, level),
            path => PlayerHelper.IsScenePath(path) ? PlayerHelper.SkippedForRotation(path, scenesOk.Value) || screenBlocks.Value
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
    public static void Startup() => A.Startup();
    public static Task<string?> Load(Spec spec, string from, int index, bool keepPause) => A.Load(spec, from, index, keepPause);
    public static void End() => A.End();
    internal static void RetryLostDestroy() { foreach (var p in PlayerProgram.Known) p.RetryLostDestroy(); }
    public static void Forget() { foreach (var p in PlayerProgram.Known) p.Forget(); } // `stop` destroys every program
    public static bool PrevIsNoOp() => A.PrevIsNoOp();
    public static bool? ToggleKeep() => A.ToggleKeep();
    internal static bool SwitchedOn(int generation) => A.SwitchedOn(generation);
    // All's rotation's play order (PlayerProgram.CurrentPlayOrder)
    public sealed record PlayOrder(string Path, List<string> Played, List<string> Upcoming, List<string> Cycle);
    public static PlayOrder? CurrentPlayOrder() => A.CurrentPlayOrder();
    public static bool Kept() => A.Kept();
    public static void Next() => A.Next();
    public static void Prev() => A.Prev();
    public static void Random() => A.Random();
    public static void SetRotation(int intervalSeconds, bool advance) => A.SetRotation(intervalSeconds, advance);
    public static void SetLimits(int maxSeconds, bool separate, int scenesAfterSeconds) => A.SetLimits(maxSeconds, separate, scenesAfterSeconds);
    public static void SetTransition() => A.SetTransition();
    public static void SetOrder(bool shuffle) => A.SetOrder(shuffle);
    public static void SetStartMode(string mode) => A.SetStartMode(mode);
    public static void SetWhileParked(bool rotate) => A.SetWhileParked(rotate);
    public static void SetItems(IReadOnlyList<string> paths, string? key = null) => A.SetItems(paths, key);

    // An item's own values or the globals changed: every program that plays it gets them
    public static void PushItem(string path) { foreach (var p in PlayerProgram.Known) p.PushItem(path); }
    public static void PushItems() { foreach (var p in PlayerProgram.Known) p.PushItems(); }
    public static void PushDefaults() { foreach (var p in PlayerProgram.Known) p.PushDefaults(); }

    // every program's mirror seeded from the player: a screen's program it holds (a backend started since it was
    // loaded) is met here first
    public static void Sync()
    {
        PlayerProgram.MeetPlayers();
        foreach (var p in PlayerProgram.Known) p.Sync();
    }
    // a program event goes to the program it names
    internal static void OnEvent(string kind, JsonElement e) => PlayerProgram.OfEvent(e)?.OnEvent(kind, e);
    internal static void OnRestarted() { foreach (var p in PlayerProgram.Known) p.OnRestarted(); }
    public static void Reapply() { foreach (var p in PlayerProgram.Known) p.Reapply(); }
}
