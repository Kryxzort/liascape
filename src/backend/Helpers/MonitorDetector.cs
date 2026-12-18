using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.Linq;
using System.Text.Json;
using System.Text.Json.Serialization;
using System.Text.RegularExpressions;
using System.Threading;
using System.Threading.Tasks;

namespace Liascape.Helpers;

// A detected output: its name, current refresh rate, and whether it's the primary (main) display.
// X/Y are the layout origin (used server-side to pick the primary); Make/Model/Serial the monitor's identity where the
// compositor reports it ("" else: a screen's serial when the player's output description has none). None of them is part of
// the /monitors contract.
[Liascape.Web.ApiShape] public record MonitorInfo(string Name, int RefreshHz, bool Primary)
{
    [JsonIgnore] public int X { get; init; }
    [JsonIgnore] public int Y { get; init; }
    [JsonIgnore] public string Make { get; init; } = "";
    [JsonIgnore] public string Model { get; init; } = "";
    [JsonIgnore] public string Serial { get; init; } = "";
}

public static class MonitorDetector
{
    public static async Task<List<MonitorInfo>> DetectAsync()
    {
        // hyprctl monitors -j: [{ name, refreshRate (Hz float), focused (bool) }]
        // hyprctl needs HYPRLAND_INSTANCE_SIGNATURE, which a systemd user unit / boot daemon doesn't
        // inherit → discover the running instance from the runtime dir instead of failing over.
        var hypr = await TryAsync("hyprctl", ["monitors", "-j"], ParseMonitors, HyprlandEnv());
        if (hypr != null) return hypr;

        // swaymsg -t get_outputs: [{ name, focused, primary, current_mode:{ refresh (mHz) } }]
        var sway = await TryAsync("swaymsg", ["-t", "get_outputs"], ParseMonitors);
        if (sway != null) return sway;

        // wlr-randr --json: any wlroots compositor (river, Wayfire, labwc, …) → [{ name, position{x,y},
        // modes:[{ refresh (Hz float), current }] }]. No "primary" → derived from layout origin.
        var wlr = await TryAsync("wlr-randr", ["--json"], ParseWlrRandr);
        if (wlr != null) return wlr;

        // xrandr: universal X11 + XWayland fallback (covers GNOME/KDE/XFCE/etc. on X11, and most Wayland
        // sessions via XWayland). Has a real "primary" flag. Text output, parsed below.
        var xr = await TryAsync("xrandr", [], ParseXrandr);
        if (xr != null) return xr;

        return [];
    }

    // Extra env for hyprctl when HYPRLAND_INSTANCE_SIGNATURE isn't inherited: the live instance is the
    // newest $XDG_RUNTIME_DIR/hypr/<sig>/ that still has its control socket.
    private static Dictionary<string, string>? HyprlandEnv()
    {
        if (!string.IsNullOrEmpty(Environment.GetEnvironmentVariable("HYPRLAND_INSTANCE_SIGNATURE"))) return null;
        try
        {
            var rt = Environment.GetEnvironmentVariable("XDG_RUNTIME_DIR");
            if (string.IsNullOrEmpty(rt)) return null;
            var hyprDir = System.IO.Path.Combine(rt, "hypr");
            if (!System.IO.Directory.Exists(hyprDir)) return null;
            var sig = System.IO.Directory.GetDirectories(hyprDir)
                .Where(d => System.IO.File.Exists(System.IO.Path.Combine(d, ".socket.sock")))
                .OrderByDescending(d => System.IO.Directory.GetLastWriteTimeUtc(d))
                .Select(System.IO.Path.GetFileName)
                .FirstOrDefault();
            return sig == null ? null : new() { ["HYPRLAND_INSTANCE_SIGNATURE"] = sig };
        }
        catch { return null; }
    }

    // `cmd` with its arguments as a list (.claude/rules/backend/api.md § Security), its output parsed; null when it isn't
    // there, fails, or takes over 3 s
    private static async Task<List<MonitorInfo>?> TryAsync(string cmd, string[] args, Func<string, List<MonitorInfo>?> parse,
        Dictionary<string, string>? env = null)
    {
        try
        {
            var psi = new ProcessStartInfo(cmd, args) { RedirectStandardOutput = true };
            if (env != null) foreach (var (k, v) in env) psi.Environment[k] = v;
            using var proc = Process.Start(psi);
            if (proc == null) return null;
            using var cts = new CancellationTokenSource(TimeSpan.FromSeconds(3));
            string output;
            try
            {
                output = await proc.StandardOutput.ReadToEndAsync(cts.Token);
                await proc.WaitForExitAsync(cts.Token);
            }
            catch (OperationCanceledException)
            {
                try { proc.Kill(); } catch { }
                return null;
            }
            if (proc.ExitCode != 0) return null;
            return parse(output);
        }
        catch { return null; }
    }

    private static List<MonitorInfo>? ParseMonitors(string json)
    {
        using var doc = JsonDocument.Parse(json);
        var list = new List<MonitorInfo>();
        foreach (var e in doc.RootElement.EnumerateArray())
        {
            if (!e.TryGetProperty("name", out var n) || n.GetString() is not { Length: > 0 } name) continue;

            int hz = 0;
            // Hyprland: "refreshRate" in Hz (float, e.g. 143.97)
            if (e.TryGetProperty("refreshRate", out var rr) && rr.ValueKind == JsonValueKind.Number)
                hz = (int)Math.Round(rr.GetDouble());
            // Sway: "current_mode": { "refresh": mHz (e.g. 144000) }
            else if (e.TryGetProperty("current_mode", out var cm) && cm.ValueKind == JsonValueKind.Object
                     && cm.TryGetProperty("refresh", out var rf) && rf.ValueKind == JsonValueKind.Number)
                hz = (int)Math.Round(rf.GetDouble() / 1000.0);
            if (hz <= 0) hz = 60; // safe fallback

            // Sway exposes a real "primary" flag; honor it. (Hyprland has none — handled below by layout.)
            bool primary = e.TryGetProperty("primary", out var pr) && pr.ValueKind == JsonValueKind.True;
            // layout origin (0,0) = the conventional main display; stable, unlike "focused" (cursor-dependent)
            int x = e.TryGetProperty("x", out var xe) && xe.ValueKind == JsonValueKind.Number ? xe.GetInt32() : int.MaxValue;
            int y = e.TryGetProperty("y", out var ye) && ye.ValueKind == JsonValueKind.Number ? ye.GetInt32() : int.MaxValue;

            list.Add(new MonitorInfo(name, hz, primary) { X = x, Y = y, Make = Str(e, "make"), Model = Str(e, "model"), Serial = Str(e, "serial") });
        }
        return ResolvePrimary(list);
    }

    // a string member, "" when absent, not a string, or the compositors' "Unknown"
    private static string Str(JsonElement e, string key) =>
        e.TryGetProperty(key, out var v) && v.ValueKind == JsonValueKind.String && v.GetString() is { } s && s != "Unknown" ? s.Trim() : "";

    // wlr-randr --json: [{ name, enabled, position:{x,y}, modes:[{ refresh (Hz float), current (bool) }] }].
    // No primary concept → derived from layout origin by ResolvePrimary.
    private static List<MonitorInfo>? ParseWlrRandr(string json)
    {
        using var doc = JsonDocument.Parse(json);
        var list = new List<MonitorInfo>();
        foreach (var e in doc.RootElement.EnumerateArray())
        {
            if (e.TryGetProperty("enabled", out var en) && en.ValueKind == JsonValueKind.False) continue;
            if (!e.TryGetProperty("name", out var n) || n.GetString() is not { Length: > 0 } name) continue;
            int hz = 0;
            if (e.TryGetProperty("modes", out var modes) && modes.ValueKind == JsonValueKind.Array)
                foreach (var m in modes.EnumerateArray())
                    if (m.TryGetProperty("current", out var cur) && cur.ValueKind == JsonValueKind.True)
                    {
                        if (m.TryGetProperty("refresh", out var rf) && rf.ValueKind == JsonValueKind.Number)
                            hz = (int)Math.Round(rf.GetDouble());
                        break;
                    }
            if (hz <= 0) hz = 60;
            int x = int.MaxValue, y = int.MaxValue;
            if (e.TryGetProperty("position", out var pos) && pos.ValueKind == JsonValueKind.Object)
            {
                if (pos.TryGetProperty("x", out var xe) && xe.ValueKind == JsonValueKind.Number) x = xe.GetInt32();
                if (pos.TryGetProperty("y", out var ye) && ye.ValueKind == JsonValueKind.Number) y = ye.GetInt32();
            }
            list.Add(new MonitorInfo(name, hz, false) { X = x, Y = y, Make = Str(e, "make"), Model = Str(e, "model"), Serial = Str(e, "serial") });
        }
        return ResolvePrimary(list);
    }

    // xrandr text: a connected line "<name> connected [primary] WxH+X+Y ..." then indented mode lines;
    // the active mode is the one flagged with '*'. Universal X11/XWayland fallback (real "primary").
    private static readonly Regex _xConn = new(
        @"^(\S+) connected( primary)?(?: (\d+)x(\d+)\+(\d+)\+(\d+))?", RegexOptions.Compiled);
    private static readonly Regex _xMode = new(@"^\s+\d+x\d+\s+(.*)$", RegexOptions.Compiled);
    private static readonly Regex _xRate = new(@"([\d.]+)\*", RegexOptions.Compiled);
    private static List<MonitorInfo>? ParseXrandr(string text)
    {
        var list = new List<MonitorInfo>();
        string? name = null; bool primary = false; int x = int.MaxValue, y = int.MaxValue, hz = 0;
        void Flush() { if (name != null) list.Add(new MonitorInfo(name, hz > 0 ? hz : 60, primary) { X = x, Y = y }); }
        foreach (var line in text.Split('\n'))
        {
            var c = _xConn.Match(line);
            if (c.Success && line.Contains(" connected"))
            {
                Flush();
                name = c.Groups[1].Value; primary = c.Groups[2].Success; hz = 0;
                x = c.Groups[5].Success ? int.Parse(c.Groups[5].Value) : int.MaxValue;
                y = c.Groups[6].Success ? int.Parse(c.Groups[6].Value) : int.MaxValue;
                continue;
            }
            if (line.Contains(" disconnected")) { Flush(); name = null; continue; }
            // active mode line carries '*' next to the current refresh rate
            if (name != null && hz == 0)
            {
                var mm = _xMode.Match(line);
                if (mm.Success)
                {
                    var r = _xRate.Match(mm.Groups[1].Value);
                    if (r.Success && double.TryParse(r.Groups[1].Value, System.Globalization.CultureInfo.InvariantCulture, out var d))
                        hz = (int)Math.Round(d);
                }
            }
        }
        Flush();
        return ResolvePrimary(list);
    }

    // Ensure exactly one primary: keep a real flag if present, else the monitor at origin (0,0),
    // else the top-left-most. (Wayland has no primary concept — this is the conventional main display.)
    private static List<MonitorInfo>? ResolvePrimary(List<MonitorInfo> list)
    {
        if (list.Count == 0) return null;
        if (list.Count(m => m.Primary) != 1)
        {
            var main = list.FirstOrDefault(m => m.X == 0 && m.Y == 0)
                ?? list.OrderBy(m => m.Y).ThenBy(m => m.X).First();
            list = list.Select(m => m with { Primary = ReferenceEquals(m, main) }).ToList();
        }
        return list;
    }
}
