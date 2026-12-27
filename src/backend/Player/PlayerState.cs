using System;
using System.Collections.Generic;
using System.Linq;
using System.Text.Json;
using Liascape.Models;

namespace Liascape.Player;

// One `state` read of the player and what the quick switcher's list takes from it: which screens are connected, what a
// target ("all" or a screen's id) shows and its rotation's play order. All of one moment, so a switch or a step between two
// reads can't make them disagree. Reads only: nothing is synced, saved or started.
// Guard: player-selftest PlayerStateAssertions; scripts/test-switcher.sh § list "a rotation that steps"
public sealed class PlayerState
{
    // a rotation's play order: what plays, the history before it (oldest first), what successive nexts play to the cycle's
    // end (the player's `Order::upcoming`) and the whole cycle
    public sealed record PlayOrder(string Path, List<string> Played, List<string> Upcoming, List<string> Cycle);

    private readonly JsonElement? _st; // null: no player, or no answer

    internal PlayerState(JsonElement? st) => _st = st;

    public static PlayerState Read()
    {
        var client = LiascapePlayerClient.Shared;
        if (!client.SocketExists) return new(null);
        try
        {
            // named as the readers below name it: that is how scripts/check-player-api-schema.py knows whose fields they read
            var st = client.Call("state", null, LiascapePlayerClient.QuickMs);
            return new(st);
        }
        catch (LiascapePlayerException) { return new(null); }
    }

    // The connected screens: id → connector, found as the screen sync finds them. `f` is the caller's own copy: it gets the
    // screens as they are now (a new one added), nothing is saved. null = not known.
    public Dictionary<string, string>? Connected(ScreensFile f) =>
        _st == null ? null : LiascapePlayerScreens.Recognise(f, Outputs().Select(LiascapePlayerScreens.SeenOf).OfType<SeenOutput>());

    // The running rotation of `target`, null with none.
    public PlayOrder? Order(string target)
    {
        if (_st is not { } st || !st.TryGetProperty("programs", out var progs)) return null;
        foreach (var pr in Items(progs))
        {
            if (Str(pr, "id") != PlayerProgram.For(target).Id || Str(pr, "path") is not { Length: > 0 } path) continue;
            List<string> Paths(string name) =>
                pr.TryGetProperty(name, out var a) ? [.. Items(a).Where(x => x.ValueKind == JsonValueKind.String).Select(x => x.GetString()!)] : [];
            var history = Paths("history");
            int hi = pr.TryGetProperty("history_index", out var h) && h.TryGetInt32(out var hv) ? hv : history.Count - 1;
            return new PlayOrder(path, [.. history.Take(Math.Clamp(hi, 0, history.Count))], Paths("upcoming"), Paths("order"));
        }
        return null;
    }

    // What the first of `connectors` that shows something shows, in the player's order of its outputs (null = any output):
    // the source its layer has, an effect's incoming side, else the restored one it waits for (the player's `cur:` rule).
    public string? Shown(IReadOnlyCollection<string>? connectors)
    {
        if (_st is not { } st || !st.TryGetProperty("graph", out var g) || g.ValueKind != JsonValueKind.Object) return null;
        foreach (var o in Outputs())
        {
            var name = Str(o, "name");
            if (connectors != null && !connectors.Contains(name)) continue;
            var content = g.TryGetProperty($"lay:{name}:main", out var lay) ? Str(lay, "content") : "";
            if (content.Length == 0) content = Str(o, "pending");
            else if (g.TryGetProperty(content, out var c) && Str(c, "kind") == "effect") content = Str(c, "to");
            if (content.Length > 0 && g.TryGetProperty(content, out var src) && Str(src, "path") is { Length: > 0 } path) return path;
        }
        return null;
    }

    private IEnumerable<JsonElement> Outputs() => _st is { } st && st.TryGetProperty("outputs", out var outs) ? Items(outs) : [];

    private static IEnumerable<JsonElement> Items(JsonElement a) => a.ValueKind == JsonValueKind.Array ? a.EnumerateArray() : [];

    private static string Str(JsonElement e, string name) =>
        e.TryGetProperty(name, out var v) && v.ValueKind == JsonValueKind.String ? v.GetString() ?? "" : "";
}
