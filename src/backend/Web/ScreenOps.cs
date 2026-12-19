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

    public static ScreensView View() => LiascapePlayerScreens.View();

    // `POST /screens/{id}`: `name` (1–40 characters, trimmed), `use` ("Don't use this screen" = false), `x` / `y` (the
    // screen dragged in Liascape's arrangement), `follow: true` (back on All). → null = saved and on the player,
    // NoSuchScreen (404) or why not (400). Nothing is saved when any field is refused.
    public static string? Patch(string id, JsonElement body)
    {
        if (body.ValueKind != JsonValueKind.Object) return "the body is a JSON object";
        string? name = null; bool? use = null, follow = null; int? x = null, y = null;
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
            if (name != null) s.Name = name;
            if (use is bool u) s.Use = u;
            if (x is int nx) { s.X = nx; s.Arranged = true; }
            if (y is int ny) { s.Y = ny; s.Arranged = true; }
        });
        if (refused != null) return refused;
        if (follow == true) Follow(id);
        // the reply means it is on the player (a player that doesn't answer gets it at the next sync)
        LiascapePlayerScreens.Sync().Wait(TimeSpan.FromSeconds(3));
        LiascapePlayerScreens.Announce();
        return null;
    }

    // `POST /apply {path, screen}`: the most recent action wins. "all" → every screen follows All again (their own
    // wallpapers end) and All plays `path`; a screen's id → that screen gets `path` as its own, the others stay as they
    // are. → null = done, else why not (409). A file that can't play throws (as an apply on All always did).
    // Guard: adapter IT § "screens: apply on a screen (most recent wins)"; docs/decisions.md § "The most recent action wins"
    public static string? ApplyOn(string target, string path)
    {
        if (target == "all")
        {
            PlayerHelper.CheckApplicable(path);
            RejoinAll();
            PlayerHelper.Apply(path);
            // only LastSession: saving a whole settings copy loaded before the switch reverted a /settings change made meanwhile
            SettingsService.Update(x => x.LastSession = new LastSession { Paths = [path] });
            return null;
        }
        if (OwnRefusal(target) is string refused) return refused;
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
    // back to `all` on the next sync, queued ahead of whatever All plays next.
    public static void RejoinAll()
    {
        var own = new List<string>();
        ScreensService.Update(f =>
        {
            own.Clear();
            foreach (var s in f.Screens.Where(s => !s.Follow || s.Session != null)) { s.Follow = true; s.Session = null; own.Add(s.Id); }
        });
        LiascapePlayerMedia.ForgetScreenIntent(null);
        foreach (var id in own) PlayerProgram.For(id).End(); // their rotations end before the groups change
        if (own.Count > 0) _ = LiascapePlayerScreens.Sync();
    }

    // `/next` `/prev` `/random {screen}`: "all" → All's (a rotation's verb, else the library's next) while a screen follows
    // it, and every connected screen of its own its own; a screen's id → that screen's only. Throws (409) when nothing
    // can play. Guard: adapter IT § "screens: a playlist per screen"
    public static string? Step(string target, string verb)
    {
        var connected = LiascapePlayerScreens.Connected;
        if (target != "all")
        {
            if (OwnRefusal(target) is string refused) return refused;
            if (ScreensService.Load().Screens.FirstOrDefault(s => s.Id == target) is { Follow: true }) target = "all"; // it shows All's
            else { PlayerHelper.StepScreen(target, verb); return null; }
        }
        var f = ScreensService.Load();
        bool follower = connected.Count == 0 || f.Screens.Any(s => s.Follow && connected.ContainsKey(s.Id));
        if (follower)
        {
            if (verb == "next") PlayerHelper.NextWallpaper(); else if (verb == "prev") PlayerHelper.PreviousWallpaper(); else PlayerHelper.ApplyRandom();
        }
        foreach (var s in f.Screens.Where(s => !s.Follow && s.Use && connected.ContainsKey(s.Id))) PlayerHelper.StepScreen(s.Id, verb);
        return null;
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
