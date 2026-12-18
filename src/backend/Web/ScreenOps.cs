using System;
using System.Linq;
using System.Text.Json;
using Liascape.Helpers;
using Liascape.Player;

namespace Liascape.Web;

// The screens' API (`/screens`): each screen's own setup and the carousel's selection, saved field-level in
// `screens.json` (Helpers/ScreensService.cs) and put on the player by a screen sync (Player/LiascapePlayerScreens.cs).
public static class ScreenOps
{
    public const string NoSuchScreen = "no such screen";

    public static ScreensView View() => LiascapePlayerScreens.View();

    // `POST /screens/{id}`: `name` (1–40 characters, trimmed), `use` ("Don't use this screen" = false), `x` / `y` (the
    // screen dragged in Liascape's arrangement). → null = saved and on the player, NoSuchScreen (404) or why not (400).
    // Nothing is saved when any field is refused.
    public static string? Patch(string id, JsonElement body)
    {
        if (body.ValueKind != JsonValueKind.Object) return "the body is a JSON object";
        string? name = null; bool? use = null; int? x = null, y = null;
        foreach (var p in body.EnumerateObject())
        {
            switch (p.Name)
            {
                case "name":
                    if (p.Value.ValueKind != JsonValueKind.String) return "name is a string";
                    name = p.Value.GetString()!.Trim();
                    if (name.Length is < 1 or > 40) return "A screen's name is 1 to 40 characters";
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
        // the reply means it is on the player (a player that doesn't answer gets it at the next sync)
        LiascapePlayerScreens.Sync().Wait(TimeSpan.FromSeconds(3));
        LiascapePlayerScreens.Announce();
        return null;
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
