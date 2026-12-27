using System;
using System.Collections.Generic;
using System.Linq;
using Liascape.Models;

namespace Liascape.Player;

// One output as liascape-player reports it (`state.outputs`), with its serial where one is known.
public sealed record SeenOutput(string Connector, string Make, string Model, string Serial, int X, int Y, int Width, int Height,
    int LogicalWidth, int LogicalHeight);

// Which remembered screen a seen monitor is. Pure (Guard: player-selftest ScreenIdentityAssertions).
public static class ScreenIdentity
{
    // The setup `seen` is, or null for a new screen. A serial with the same make + model wins wherever it is plugged in;
    // without one (or for a setup saved before its serial was known), make + model + connector — two monitors of one model
    // without serials can't be told apart otherwise. A setup whose serial differs is another monitor even on the same
    // connector. Never an id in `takenIds` (a setup already matched to another output of this pass).
    public static ScreenSetup? Match(IReadOnlyList<ScreenSetup> known, SeenOutput seen, ISet<string> takenIds)
    {
        bool SameModel(ScreenSetup s) => s.Make == seen.Make && s.Model == seen.Model;
        var free = known.Where(s => !takenIds.Contains(s.Id)).ToList();
        if (seen.Serial.Length > 0 && free.FirstOrDefault(s => SameModel(s) && s.Serial == seen.Serial) is { } bySerial)
            return bySerial;
        return free.FirstOrDefault(s => SameModel(s) && s.Connector == seen.Connector
                                        && (s.Serial.Length == 0 || seen.Serial.Length == 0 || s.Serial == seen.Serial));
    }

    // The serial in a compositor's output description, "<make> <model> <serial> (<connector>)" (wlroots, Hyprland, KWin
    // write it so), else "".
    public static string SerialFrom(string description, string make, string model, string connector)
    {
        if (string.IsNullOrEmpty(description)) return "";
        var d = description.Trim();
        var tail = $" ({connector})";
        if (d.EndsWith(tail, StringComparison.Ordinal)) d = d[..^tail.Length];
        var head = $"{make} {model}";
        if (head.Trim().Length == 0 || !d.StartsWith(head, StringComparison.Ordinal)) return "";
        var serial = d[head.Length..].Trim();
        return serial == "Unknown" ? "" : serial;
    }

    // A new screen's name: its model, else its connector; a name already in use gets " 2", " 3"…
    public static string DefaultName(SeenOutput seen, IEnumerable<string> namesInUse)
    {
        var used = new HashSet<string>(namesInUse, StringComparer.OrdinalIgnoreCase);
        var name = seen.Model.Trim().Length > 0 ? seen.Model.Trim() : seen.Connector;
        if (!used.Contains(name)) return name;
        for (var n = 2; ; n++)
            if (!used.Contains($"{name} {n}")) return $"{name} {n}";
    }

    // The carousel's order: left to right by Liascape's arrangement, then top to bottom, then by id.
    public static List<ScreenSetup> InOrder(IEnumerable<ScreenSetup> screens) =>
        screens.OrderBy(s => s.X).ThenBy(s => s.Y).ThenBy(s => s.Id, StringComparer.Ordinal).ToList();
}
