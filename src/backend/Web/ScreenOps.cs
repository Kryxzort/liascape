using System;
using System.Collections.Generic;
using System.Linq;
using System.Text.Json;
using Liascape.Helpers;
using Liascape.Models;
using Liascape.Player;

namespace Liascape.Web;

// The screens' API (`/screens`): each screen's own setup and the carousel's selection, saved field-level in
// `screens.json` (Helpers/ScreensService.cs) and put on the player by a screen sync (Player/LiascapePlayerScreens.cs).
public static class ScreenOps
{
    public const string NoSuchScreen = "no such screen";

    public static ScreensView View()
    {
        FocusedOutput.Refresh(); // the compositor may have started, or gone, since it was last asked
        foreach (var id in LiascapePlayerScreens.OwnTargets().Prepend("all")) PlayerProgram.For(id).ReadHold(); // as the player has it
        return LiascapePlayerScreens.View();
    }

    // `POST /screens/{id}`: `name` (1–40 characters, trimmed), `use` ("Don't use this screen" = false), `x` / `y` (the
    // screen dragged in Liascape's arrangement), `follow: true` (back on All). → null = saved and on the player,
    // NoSuchScreen (404) or why not (400). Nothing is saved when any field is refused.
    public static string? Patch(string id, JsonElement body)
    {
        if (body.ValueKind != JsonValueKind.Object) return "the body is a JSON object";
        string? name = null; bool? use = null, follow = null, muted = null, allowScenes = null; int? x = null, y = null;
        // (given, value): a null value given = back to the global
        (bool Set, string? V) fit = default; (bool Set, int? V) fpsCap = default, sceneFps = default, volume = default; (bool Set, double? V) speed = default;
        foreach (var p in body.EnumerateObject())
        {
            switch (p.Name)
            {
                case "name":
                    if (p.Value.ValueKind != JsonValueKind.String) return "name is a string";
                    name = p.Value.GetString()!.Trim();
                    if (name.Length is < 1 or > 40) return "A screen's name is 1 to 40 characters";
                    break;
                case "follow":
                    if (p.Value.ValueKind is not (JsonValueKind.True or JsonValueKind.False)) return "follow is true or false";
                    if (!p.Value.GetBoolean()) return "A screen gets its own wallpaper by applying or playing on it";
                    follow = true;
                    break;
                case "use":
                    if (p.Value.ValueKind is not (JsonValueKind.True or JsonValueKind.False)) return "use is true or false";
                    use = p.Value.GetBoolean();
                    break;
                case "x" or "y":
                    if (p.Value.ValueKind != JsonValueKind.Number || !p.Value.TryGetInt32(out var v)) return $"{p.Name} is a whole number";
                    if (p.Name == "x") x = v; else y = v;
                    break;
                case "fit":
                    if (p.Value.ValueKind == JsonValueKind.Null) { fit = (true, null); break; }
                    if (p.Value.ValueKind != JsonValueKind.String || p.Value.GetString() is not ("fill" or "fit")) return "fit is \"fill\", \"fit\" or null";
                    fit = (true, p.Value.GetString());
                    break;
                case "fpsCap" or "sceneFps" or "volume":
                    int? n = null;
                    if (p.Value.ValueKind != JsonValueKind.Null)
                    {
                        if (p.Value.ValueKind != JsonValueKind.Number || !p.Value.TryGetInt32(out var given)) return $"{p.Name} is a whole number or null";
                        int most = p.Name == "volume" ? 100 : 480;
                        if (given < 0 || given > most) return $"{p.Name} is 0 to {most}";
                        n = given;
                    }
                    if (p.Name == "volume") volume = (true, n); else if (p.Name == "fpsCap") fpsCap = (true, n); else sceneFps = (true, n);
                    break;
                case "speed":
                    if (p.Value.ValueKind == JsonValueKind.Null) { speed = (true, null); break; }
                    if (p.Value.ValueKind != JsonValueKind.Number || p.Value.GetDouble() is var sp && sp is < 0.1 or > 4.0) return "speed is 0.1 to 4 or null";
                    speed = (true, p.Value.GetDouble());
                    break;
                case "muted":
                    if (p.Value.ValueKind is not (JsonValueKind.True or JsonValueKind.False)) return "muted is true or false";
                    muted = p.Value.GetBoolean();
                    break;
                case "allowScenes":
                    if (p.Value.ValueKind == JsonValueKind.Null) { allowScenes = true; break; } // the default: scenes allowed
                    if (p.Value.ValueKind is not (JsonValueKind.True or JsonValueKind.False)) return "allowScenes is true, false or null";
                    allowScenes = p.Value.GetBoolean();
                    break;
                default:
                    return $"unknown field {p.Name}";
            }
        }
        string? refused = null;
        var connected = LiascapePlayerScreens.Connected;
        ScreensService.Update(f =>
        {
            var s = f.Screens.FirstOrDefault(s => s.Id == id);
            if (s == null) { refused = NoSuchScreen; return; }
            // at least one screen stays in use: the compositor's own background on every screen is "Stop"
            if (use == false && s.Use && connected.ContainsKey(id)
                && !f.Screens.Any(o => o.Id != id && o.Use && connected.ContainsKey(o.Id)))
            { refused = $"{s.Name} is the last screen in use"; return; }
            // a follower plays All's source: its sound, speed and frame rate can only be All's
            if (s.Follow && (volume.Set || speed.Set || fpsCap.Set || muted != null))
            { refused = $"{s.Name} follows All: its sound, speed and frame rate are All's"; return; }
            // its part of one picture is fitted, and drawn, with the others'
            if ((fit.Set || sceneFps.Set) && connected.TryGetValue(id, out var at) && ScreenSpan.Parts(f, connected).GetValueOrDefault(at) != null)
            { refused = $"{s.Name} shows part of one picture: its {(fit.Set ? "fit" : "scene frame rate")} is All's"; return; }
            if (name != null) s.Name = name;
            if (fit.Set) s.Fit = fit.V;
            if (fpsCap.Set) s.FpsCap = fpsCap.V;
            if (sceneFps.Set) s.SceneFps = sceneFps.V; // on the player with the sync below
            if (volume.Set) s.Volume = volume.V;
            if (speed.Set) s.Speed = speed.V;
            if (muted is bool m) s.Muted = m;
            if (allowScenes is bool al) s.AllowScenes = al;
            if (use is bool u) s.Use = u;
            if (x is int nx) { s.X = nx; s.Arranged = true; }
            if (y is int ny) { s.Y = ny; s.Arranged = true; }
        });
        if (refused != null) return refused;
        if (follow == true) Follow(id);
        // the reply means it is on the player (a player that doesn't answer gets it at the next sync)
        LiascapePlayerScreens.Sync().Wait(TimeSpan.FromSeconds(3));
        if (follow == true) LiascapePlayerMedia.ShowAllAgain().Wait(TimeSpan.FromSeconds(3));
        // the screen level is one more input of the resolver: one pass over every source, and every program's next B
        // (its defaults, its items' scene skips)
        if (fit.Set || fpsCap.Set || volume.Set || speed.Set || muted != null || allowScenes != null) LiascapePlayerMedia.ApplyEffective();
        LiascapePlayerScreens.Announce();
        return null;
    }

    // `POST /screens/all {keybinds?: "all"|"focused"|"picked", soundFrom?: [<screen id>|"all"|"loudest"…], span?, spanFit?: "fill"|"fit"|"stretch"|null}`:
    // what the keybinds act on, the order of who is heard (ScreenRules.SoundOrder completes it), and
    // whether All's wallpaper is one picture across the screens following it, and its fit there. → null, or why not (400).
    // Guards: adapter IT § "screens: per-screen settings live", § "screens: one picture across the screens"
    public static string? PatchAll(JsonElement body)
    {
        if (body.ValueKind != JsonValueKind.Object) return "the body is a JSON object";
        string? keybinds = null; List<string>? soundFrom = null; bool? span = null; (bool Set, string? V) spanFit = default;
        foreach (var p in body.EnumerateObject())
        {
            var v = p.Value.ValueKind == JsonValueKind.String ? p.Value.GetString() : null;
            switch (p.Name)
            {
                case "keybinds": if (v is not ("all" or "focused" or "picked")) return "keybinds is \"all\", \"focused\" or \"picked\""; keybinds = v; break;
                case "soundFrom":
                    if (p.Value.ValueKind != JsonValueKind.Array || p.Value.EnumerateArray().Any(e => e.ValueKind != JsonValueKind.String))
                        return "soundFrom is a list of screen ids, \"all\" and \"loudest\"";
                    soundFrom = p.Value.EnumerateArray().Select(e => e.GetString()!).ToList();
                    break;
                case "span":
                    if (p.Value.ValueKind is not (JsonValueKind.True or JsonValueKind.False)) return "span is true or false";
                    span = p.Value.GetBoolean();
                    break;
                case "spanFit":
                    if (p.Value.ValueKind != JsonValueKind.Null && v is not ("fill" or "fit" or "stretch")) return "spanFit is \"fill\", \"fit\", \"stretch\" or null";
                    spanFit = (true, v);
                    break;
                default: return $"unknown field {p.Name}";
            }
        }
        ScreensService.Update(f =>
        {
            if (keybinds != null) f.Keybinds = keybinds;
            if (soundFrom != null) f.SoundFrom = soundFrom;
            if (span is bool on) f.Span = on;
            if (spanFit.Set) f.SpanFit = spanFit.V;
        });
        // on the player when the reply comes, as a screen's own setup is
        if (span != null || soundFrom != null) LiascapePlayerScreens.Sync().Wait(TimeSpan.FromSeconds(3));
        if (spanFit.Set) LiascapePlayerMedia.ApplyEffective();
        LiascapePlayerScreens.Announce();
        return null;
    }

    // Why a Play / apply of `path` on `target` can't for the scenes rule: on All, as the screens are once all follow
    public static string? PlayRefusal(string target, string path) =>
        target == "all"
            ? ScreenRules.SceneRefusal("all", PlayerHelper.IsScenePath(path), AfterRejoin(ScreensService.Load()), LiascapePlayerScreens.ConnectedIds)
            : SceneRefusal(target, path);

    // Why `path` can't play on `target` ("all" or a screen's id) for its scenes rule, else null.
    public static string? SceneRefusal(string target, string path) =>
        ScreenRules.SceneRefusal(target, PlayerHelper.IsScenePath(path), ScreensService.Load(), LiascapePlayerScreens.ConnectedIds);

    // `POST /apply {path, screen}`: the most recent action wins. "all" → every screen follows All again (their own
    // wallpapers end) and All plays `path`; a screen's id → that screen gets `path` as its own, the others stay as they
    // are. → null = done, else why not (409). A file that can't play throws (as an apply on All always did).
    // Guard: adapter IT § "screens: apply on a screen (most recent wins)"; docs/decisions.md § "The most recent action wins"
    public static string? ApplyOn(string target, string path)
    {
        if (target == "all")
        {
            // All rejoins every screen first: what blocks All's scenes is a follower's rule after that (an own screen
            // with scenes off follows All again, and its rule then holds)
            if (PlayRefusal("all", path) is string noScenes) return noScenes;
            PlayerHelper.CheckApplicable(path);
            RejoinAll();
            PlayerHelper.Apply(path);
            // only LastSession: saving a whole settings copy loaded before the switch reverted a /settings change made meanwhile
            SettingsService.Update(x => x.LastSession = new LastSession { Paths = [path] });
            return null;
        }
        if (OwnRefusal(target) is string refused) return refused;
        if (SceneRefusal(target, path) is string noScene) return noScene;
        PlayerHelper.CheckApplicable(path);
        ScreensService.Update(f =>
        {
            if (f.Screens.FirstOrDefault(s => s.Id == target) is not { } s) return;
            s.Follow = false;
            s.Session = new LastSession { Paths = [path] };
        });
        PlayerHelper.ApplyOnScreen(target, path);
        LiascapePlayerScreens.Announce();
        return null;
    }

    // the screens as they are once every one follows All (a Play or an apply on All)
    public static ScreensFile AfterRejoin(ScreensFile f)
    {
        var copy = new ScreensFile { Keybinds = f.Keybinds, SoundFrom = [.. f.SoundFrom], Picked = f.Picked, NextId = f.NextId };
        foreach (var s in f.Screens) copy.Screens.Add(new ScreenSetup { Id = s.Id, Name = s.Name, Connector = s.Connector, Use = s.Use, AllowScenes = s.AllowScenes, Follow = true, X = s.X, Y = s.Y });
        return copy;
    }

    // Why `target` (a screen's id) can't get a wallpaper of its own now, else null.
    public static string? OwnRefusal(string target)
    {
        var s = ScreensService.Load().Screens.FirstOrDefault(s => s.Id == target);
        if (s == null) return NoSuchScreen;
        if (!LiascapePlayerScreens.Connected.ContainsKey(target)) return "That screen isn't connected";
        if (!s.Use) return "That screen isn't in use";
        return null;
    }

    // Every screen follows All again (an apply or a play on All): each one's own wallpaper is forgotten and the groups go
    // back to `all` on the next sync, queued ahead of whatever All plays next, which brings the layout.
    public static void RejoinAll()
    {
        var own = new List<string>();
        // nothing written while every screen follows All already: a screens file that can't be read (no screens then) refuses
        // the write, and must not refuse every apply and Play on All. Guard: scripts/test-cross-process.sh § apply, the app closed
        if (ScreensService.Load().Screens.Any(s => !s.Follow || s.Session != null)) ScreensService.Update(f =>
        {
            own.Clear();
            foreach (var s in f.Screens.Where(s => !s.Follow || s.Session != null)) { s.Follow = true; s.Session = null; own.Add(s.Id); }
        });
        LiascapePlayerMedia.ForgetScreenIntent(null);
        foreach (var id in own) PlayerProgram.For(id).End(); // their rotations end before the groups change
        if (own.Count > 0) _ = LiascapePlayerScreens.Sync(switchFollows: true);
    }

    // `/next` `/prev` `/random {screen}`: "all" → All's (a rotation's verb, else the library's next) while a screen follows
    // it, and every connected screen of its own its own; a screen's id → that screen's only (a follower's: All's). Throws (409) when nothing
    // can play. Guard: adapter IT § "screens: a playlist per screen"
    public static string? Step(string target, string verb)
    {
        var connected = LiascapePlayerScreens.Connected;
        if (target != "all")
        {
            if (OwnRefusal(target) is string refused) return refused;
            // a follower shows All's: All steps, the screens of their own stay
            if (ScreensService.Load().Screens.FirstOrDefault(s => s.Id == target) is { Follow: true }) { StepAll(verb); return null; }
            PlayerHelper.StepScreen(target, verb);
            return null;
        }
        var f = ScreensService.Load();
        bool follower = connected.Count == 0 || f.Screens.Any(s => s.Follow && connected.ContainsKey(s.Id));
        var steps = new List<Action>();
        if (follower) steps.Add(() => StepAll(verb));
        foreach (var s in f.Screens.Where(s => !s.Follow && s.Use && connected.ContainsKey(s.Id))) steps.Add(() => PlayerHelper.StepScreen(s.Id, verb));
        StepEach(steps);
        return null;
    }

    // each target steps on its own: one that can't (nothing it allows can play) never keeps the next from stepping; the
    // first one's why is thrown after all of them. Guard: player-selftest StepEachAssertions
    internal static void StepEach(IReadOnlyList<Action> steps)
    {
        InvalidOperationException? first = null;
        foreach (var step in steps)
            try { step(); }
            catch (InvalidOperationException e) { first ??= e; }
        if (first != null) throw new InvalidOperationException(first.Message, first);
    }

    private static void StepAll(string verb)
    {
        if (verb == "next") PlayerHelper.NextWallpaper(); else if (verb == "prev") PlayerHelper.PreviousWallpaper(); else PlayerHelper.ApplyRandom();
    }

    // `{follow: true}`: the screen shows All's again, its own wallpaper or rotation ends (the player shares a peer's picture
    // or rejoins All's program). Only an apply or a play makes a screen own.
    private static void Follow(string id)
    {
        ScreensService.Update(f =>
        {
            if (f.Screens.FirstOrDefault(s => s.Id == id) is { } s) { s.Follow = true; s.Session = null; }
        });
        PlayerProgram.For(id).End();
        LiascapePlayerMedia.ForgetScreenIntent(id);
    }

    // `POST /screens/picked {id}`: the carousel's selection, "all" or a screen's id. → null, or why not (400).
    public static string? Pick(string? target)
    {
        if (string.IsNullOrEmpty(target)) return NoSuchScreen;
        bool known = true;
        ScreensService.Update(f =>
        {
            if (target != "all" && f.Screens.All(s => s.Id != target)) { known = false; return; }
            f.Picked = target;
        });
        if (!known) return NoSuchScreen;
        LiascapePlayerScreens.Announce();
        return null;
    }
}

// `--screen` and the keybind reach: which target a playback command acts on.
// Guard: player-selftest ScreenTargetResolveAssertions, adapter IT § "screens: --screen and the keybind reach"
public static class ScreenTarget
{
    // the commands that act on one screen; every other one acts on every screen
    public static readonly IReadOnlySet<string> Commands = new HashSet<string> { "next", "previous", "random", "toggle-loop-current" };

    public static string OnlyThese(string command) =>
        $"--screen works with next, previous, random and toggle-loop-current; {command} acts on every screen";

    // `arg` null = the reach rule (Settings → the All popover's "Keybinds act on"): every screen, or the one that has the
    // focus or is picked in the carousel, while it is known, connected and in use. "all"; "focused"; else a connected screen
    // in use by its id, name (any case) or connector. `focus` asks the compositor: only called when the answer decides, as a
    // key waits for it. → (target, null) or (null, why).
    public static (string? Target, string? Error) Resolve(string? arg, ScreensFile f, IReadOnlyCollection<string> connectedIds,
        Func<FocusedOutput.Answer> focus)
    {
        bool Live(ScreenSetup s) => s.Use && connectedIds.Contains(s.Id);
        var on = ScreenIdentity.InOrder(f.Screens.Where(Live));
        string Screens() => $"(screens: {string.Join(", ", on.Select(s => $"{s.Name} ({s.Connector})"))})";
        (string? Target, string? Error) Focused()
        {
            var (output, why) = focus();
            if (output == null) return (null, $"can't tell which screen has the focus: {why}");
            return ScreenIdentity.Match(on, output, new HashSet<string>()) is { } s ? (s.Id, null)
                : (null, $"the screen with the focus, {output.Connector}, isn't one Liascape uses {Screens()}");
        }
        if (arg == null)
            return (f.Keybinds switch
            {
                "focused" => Focused().Target,
                "picked" => on.FirstOrDefault(s => s.Id == f.Picked)?.Id,
                _ => null,
            } ?? "all", null);
        var a = arg.Trim();
        if (string.Equals(a, "all", StringComparison.OrdinalIgnoreCase)) return ("all", null);
        if (string.Equals(a, "focused", StringComparison.OrdinalIgnoreCase)) return Focused();
        if ((on.FirstOrDefault(s => s.Id == a) ?? on.FirstOrDefault(s => string.Equals(s.Name, a, StringComparison.OrdinalIgnoreCase))
            ?? on.FirstOrDefault(s => s.Connector == a)) is { } hit)
            return (hit.Id, null);
        return (null, $"no screen \"{a}\" {Screens()}");
    }

    // The quick switcher's Enter by the same rule: "focused" is the screen it `opened` on (the compositor puts it on the
    // focused one), "picked" the carousel's. A screen that isn't connected or isn't in use any more is every screen, as for
    // the keybinds; so is the only one there is while it follows All (nothing to keep apart: it goes on following).
    // Guard: player-selftest ScreenTargetEnterAssertions; scripts/test-switcher.sh § "pick: the screen it opened on"
    public static string ForEnter(SeenOutput? opened, ScreensFile f, IReadOnlyCollection<string> connectedIds)
    {
        var live = f.Screens.Where(s => s.Use && connectedIds.Contains(s.Id)).ToList();
        var on = f.Keybinds switch
        {
            "picked" => live.FirstOrDefault(s => s.Id == f.Picked),
            "focused" when opened != null => ScreenIdentity.Match(live, opened, new HashSet<string>()),
            _ => null,
        };
        return on == null || (on.Follow && live.Count == 1) ? "all" : on.Id;
    }

    // Whose wallpaper, bar and rotation `target` shows: its own, or All's while it follows All. Enter continues it
    // (SwitcherOps.PickOn) and the switcher lists it (SwitcherOps.List).
    public static string ShownBy(string target, ScreensFile f) =>
        f.Screens.FirstOrDefault(s => s.Id == target) is { Follow: false } ? target : "all";

    // …against the screens as they are now
    public static string ForEnter(SwitcherOps.OpenedOn? openedOn)
    {
        // on one screen, that screen has to be known: a player that isn't running is started for it, as the play itself would
        LiascapePlayerScreens.EnsureSeen(start: ScreensService.Load().Keybinds != "all");
        return ForEnter(openedOn?.Seen(), ScreensService.Load(), LiascapePlayerScreens.ConnectedIds);
    }

    // the same against the screens as they are now; `session`: the press's (FocusedOutput)
    public static (string? Target, string? Error) Resolve(string? arg, FocusedOutput.Session? session)
    {
        LiascapePlayerScreens.EnsureSeen();
        return Resolve(arg, ScreensService.Load(), LiascapePlayerScreens.Connected.Keys.ToList(), () => FocusedOutput.Ask(session));
    }
}
