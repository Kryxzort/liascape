using System;
using System.Collections.Generic;
using System.Linq;
using Liascape.Models;

namespace Liascape.Player;

// "Show as one picture across the screens" (`ScreensFile.Span`): which part of All's picture each screen draws. Pure
// (Guard: player-selftest ScreenSpanAssertions); LiascapePlayerScreens puts it on the player.
public static class ScreenSpan
{
    public readonly record struct Rect(string Id, int X, int Y, int W, int H)
    {
        public bool Over(Rect o) => X < o.X + o.W && o.X < X + W && Y < o.Y + o.H && o.Y < Y + H;
    }

    // Every connected screen's connector → its part, [x, y, w, h, canvas w, canvas h] (the player's `out:<c>.span`), or null
    // for the whole picture. The canvas is the box round the screens in the picture: those following All, connected and in
    // use, where Liascape's arrangement has them; with fewer than two there is none. In the arrangement's logical px; one
    // connected screen whose logical size isn't known, and every size is in pixels, never a mix.
    public static Dictionary<string, int[]?> Parts(ScreensFile f, IReadOnlyDictionary<string, string> connectorOf)
    {
        var parts = connectorOf.Values.Distinct().ToDictionary(c => c, _ => (int[]?)null, StringComparer.Ordinal);
        if (!f.Span) return parts;
        var connected = ScreenIdentity.InOrder(f.Screens.Where(s => connectorOf.ContainsKey(s.Id)));
        var used = ScreenRules.InUse(connected, connectorOf.Keys.ToList());
        var inIt = connected.Where(s => s.Follow && used.Contains(s.Id)).Select(s => s.Id).ToHashSet(StringComparer.Ordinal);
        if (inIt.Count < 2) return parts;
        bool logical = connected.All(s => s.LogicalWidth > 0 && s.LogicalHeight > 0);
        var tiles = Spread(connected.Select(s => logical ? new Rect(s.Id, s.X, s.Y, s.LogicalWidth, s.LogicalHeight) : new Rect(s.Id, s.X, s.Y, s.Width, s.Height)).ToList())
            .Where(t => inIt.Contains(t.Id)).ToList();
        if (tiles.Any(t => t.W <= 0 || t.H <= 0)) return parts; // a screen that says no size has no part to give it
        int left = tiles.Min(t => t.X), top = tiles.Min(t => t.Y);
        int w = tiles.Max(t => t.X + t.W) - left, h = tiles.Max(t => t.Y + t.H) - top;
        foreach (var t in tiles) parts[connectorOf[t.Id]] = [t.X - left, t.Y - top, t.W, t.H, w, h];
        return parts;
    }

    // The screens as the arrangement's map draws them (app/ui/src/components/screenSnap.ts `spread`, the same steps): one
    // over an earlier one (a compositor that tells no positions puts every screen at 0,0) moves off it, right or down,
    // whichever way it lay. What the picture is cut by has to be what the map shows.
    public static List<Rect> Spread(IReadOnlyList<Rect> tiles)
    {
        var done = new List<Rect>();
        foreach (var t in tiles.OrderBy(t => t.X).ThenBy(t => t.Y))
        {
            var r = t;
            // each step moves past a tile, so one with a size ends; one without covers nothing
            while (done.FindIndex(o => o.Over(r)) is >= 0 and var at)
            {
                var o = done[at];
                int dx = t.X - o.X, dy = t.Y - o.Y;
                r = dy > 0 && dy > Math.Abs(dx) ? r with { Y = o.Y + o.H } : r with { X = o.X + o.W };
            }
            done.Add(r);
        }
        return tiles.Select(t => done.First(d => d.Id == t.Id)).ToList();
    }

    // How the picture lies on `connector`: on its part of one picture by All's fit for it, else by the screen's own; both
    // fall back to the global (`VideoScale`).
    public static string FitOf(string connector, ScreensFile f, IReadOnlyDictionary<string, int[]?> parts,
        IReadOnlyDictionary<string, string> connectorOf, string global) =>
        parts.GetValueOrDefault(connector) != null ? f.SpanFit ?? global
        : f.Screens.FirstOrDefault(s => connectorOf.TryGetValue(s.Id, out var c) && c == connector)?.Fit ?? global;

    // whether the player's `span` (its numbers) is that part
    public static bool Same(double[]? laid, int[]? part) =>
        laid == null ? part == null : part != null && laid.SequenceEqual(part.Select(v => (double)v));

    // whether two layouts give the same screens the same parts
    public static bool Same(IReadOnlyDictionary<string, int[]?> a, IReadOnlyDictionary<string, int[]?> b) =>
        a.Count == b.Count && a.All(p => b.TryGetValue(p.Key, out var o) && (p.Value ?? []).SequenceEqual(o ?? []));
}
