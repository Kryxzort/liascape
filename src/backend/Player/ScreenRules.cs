using System;
using System.Collections.Generic;
using System.Linq;
using Liascape.Helpers;
using Liascape.Models;

namespace Liascape.Player;

// The screen level of the settings, pure: which screen's own values a source takes, which screens are heard, where scenes
// may play. The resolver (LiascapePlayerMedia.Desired) reads them as one more input; nothing here multiplies a value.
// Guard: player-selftest ScreenLevelAssertions
public static class ScreenRules
{
    // The screen whose own values a source on `connectors` takes: the own screen those outputs all belong to. A follower
    // (its source is All's, shared) or a source across screens takes the global values.
    public static ScreenSetup? LevelOf(IReadOnlyCollection<string> connectors, IReadOnlyList<ScreenSetup> screens)
    {
        if (connectors.Count == 0) return null;
        foreach (var s in screens)
            if (!s.Follow && s.Connector.Length > 0 && connectors.All(c => c == s.Connector)) return s;
        return null;
    }

    // "First screen" for the sound rule: the first connected screen in use in the carousel's order.
    public static string? FirstConnector(IReadOnlyList<ScreenSetup> inOrder, IReadOnlyCollection<string> connected) =>
        inOrder.FirstOrDefault(s => s.Use && connected.Contains(s.Connector))?.Connector;

    // `gain.screen` of a source on `connectors`: silent when its screen is muted, or under "First screen" when the first
    // screen doesn't show it; else 0.
    public static double ScreenGainDb(IReadOnlyCollection<string> connectors, ScreenSetup? level, string sound, string? firstConnector)
    {
        if (level?.Muted == true) return MpvPropertyMap.SilentDb;
        if (sound == "first" && firstConnector != null && connectors.Count > 0 && !connectors.Contains(firstConnector)) return MpvPropertyMap.SilentDb;
        return 0;
    }

    // The screens in use (their ids): the connected ones the user hasn't marked "Don't use this screen"; when that leaves
    // none (the screens in use are unplugged), the first connected one in the carousel's order shows the wallpaper until one
    // is back — the saved choice stays.
    public static HashSet<string> InUse(IReadOnlyList<ScreenSetup> inOrder, IReadOnlyCollection<string> connectedIds)
    {
        var connected = inOrder.Where(s => connectedIds.Contains(s.Id)).ToList();
        var used = connected.Where(s => s.Use).Select(s => s.Id).ToHashSet(StringComparer.Ordinal);
        if (used.Count == 0 && connected.Count > 0) used.Add(connected[0].Id);
        return used;
    }

    // While a follower in use has scenes off, All plays no scenes: the words why, else null. By id: another monitor may be
    // on the connector a setup that isn't connected was on.
    public static string? ScenesBlockedOnAll(IReadOnlyList<ScreenSetup> inOrder, IReadOnlyCollection<string> connectedIds)
    {
        var used = InUse(inOrder, connectedIds);
        return inOrder.FirstOrDefault(s => s.Follow && !s.AllowScenes && used.Contains(s.Id)) is { } b ? $"{b.Name} doesn't allow scenes" : null;
    }

    // Why a scene can't play on `target` ("all" or a screen's id), else null.
    public static string? SceneRefusal(string target, bool isScene, ScreensFile f, IReadOnlyCollection<string> connectedIds)
    {
        if (!isScene) return null;
        if (target == "all") return ScenesBlockedOnAll(ScreenIdentity.InOrder(f.Screens), connectedIds);
        return f.Screens.FirstOrDefault(s => s.Id == target) is { AllowScenes: false } s ? $"{s.Name} doesn't allow scenes" : null;
    }
}
