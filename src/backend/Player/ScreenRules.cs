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

    // While a connected follower in use has scenes off, All plays no scenes: the words why, else null.
    public static string? ScenesBlockedOnAll(IReadOnlyList<ScreenSetup> inOrder, IReadOnlyCollection<string> connected) =>
        inOrder.FirstOrDefault(s => s.Follow && s.Use && !s.AllowScenes && connected.Contains(s.Connector)) is { } b
            ? $"{b.Name} doesn't allow scenes" : null;

    // Why a scene can't play on `target` ("all" or a screen's id), else null.
    public static string? SceneRefusal(string target, bool isScene, ScreensFile f, IReadOnlyCollection<string> connected)
    {
        if (!isScene) return null;
        if (target == "all") return ScenesBlockedOnAll(ScreenIdentity.InOrder(f.Screens), connected);
        return f.Screens.FirstOrDefault(s => s.Id == target) is { AllowScenes: false } s ? $"{s.Name} doesn't allow scenes" : null;
    }
}
