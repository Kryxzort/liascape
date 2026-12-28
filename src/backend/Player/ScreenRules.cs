using System;
using System.Collections.Generic;
using System.Linq;
using Liascape.Helpers;
using Liascape.Models;

namespace Liascape.Player;

// The screen level of the settings, pure: which screen's own values a source takes, the order of who is heard, where scenes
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

    // `gain.screen` of a source: silent on a muted screen of its own. Which screens are heard is the player's to say
    // (`player.sound_from`), so a rotation is heard right with the app closed too.
    public static double ScreenGainDb(ScreenSetup? level) => level?.Muted == true ? MpvPropertyMap.SilentDb : 0;

    // "Sound from": the entries that aren't a screen's Id
    public const string AllSound = "all", Loudest = "loudest";

    // The saved list made whole: one entry per screen known, connected or not, plus "all" and "loudest". A screen it
    // doesn't have joins behind the last screen in it; with none in it (the first save, a file without the list) the
    // screens lead it as arranged. An unknown or repeated entry goes.
    public static List<string> SoundOrder(IReadOnlyList<string>? saved, IReadOnlyList<ScreenSetup> inOrder)
    {
        var ids = inOrder.Select(s => s.Id).ToHashSet(StringComparer.Ordinal);
        var order = (saved ?? []).Where(e => e is AllSound or Loudest || (e != null && ids.Contains(e))).Distinct(StringComparer.Ordinal).ToList();
        order.InsertRange(order.FindLastIndex(ids.Contains) + 1, inOrder.Select(s => s.Id).Where(id => !order.Contains(id)).ToList());
        foreach (var e in new[] { AllSound, Loudest }) if (!order.Contains(e)) order.Add(e);
        return order;
    }

    // The list as the player takes it (`player.sound_from`): connectors for Ids, and the screens as arranged (a tie for
    // "loudest" goes to the first). A screen that isn't connected goes by the connector it was on, for a return while no
    // backend runs, unless another monitor is on it now.
    public static (List<string> Order, List<string> Screens) SoundFrom(ScreensFile f, IReadOnlyDictionary<string, string> connected)
    {
        var taken = connected.Values.ToHashSet(StringComparer.Ordinal);
        var connectorOf = new Dictionary<string, string>(connected, StringComparer.Ordinal);
        foreach (var s in f.Screens)
            if (!connectorOf.ContainsKey(s.Id) && s.Connector.Length > 0 && taken.Add(s.Connector)) connectorOf[s.Id] = s.Connector;
        var inOrder = ScreenIdentity.InOrder(f.Screens);
        return (SoundOrder(f.SoundFrom, inOrder).Select(e => e is AllSound or Loudest ? e : connectorOf.GetValueOrDefault(e)).OfType<string>().ToList(),
            inOrder.Select(s => connectorOf.GetValueOrDefault(s.Id)).OfType<string>().ToList());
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

    // "Scene frame rate" of each of the player's `outputs` (`out:<c>.scene_fps`): its screen's own ?? the global. A follower
    // has its own too: the player holds each output to its rate, so nothing drifts and no source is added. Every part of one
    // picture takes the global: two halves at different rates would tear. `laid`: the outputs drawing a part now, which hold on
    // to it until the switch that takes them out of the picture starts. Guard: player-selftest ScreenSceneFpsAssertions
    public static Dictionary<string, int> SceneFps(ScreensFile f, IEnumerable<string> outputs, IReadOnlyDictionary<string, string> connectorOf,
        IReadOnlyCollection<string> laid, int global)
    {
        var parts = ScreenSpan.Parts(f, connectorOf);
        return outputs.Distinct().ToDictionary(c => c, c => parts.GetValueOrDefault(c) != null || laid.Contains(c) ? global
            : f.Screens.FirstOrDefault(s => connectorOf.TryGetValue(s.Id, out var on) && on == c)?.SceneFps ?? global, StringComparer.Ordinal);
    }

    // Why a scene can't play on `target` ("all" or a screen's id), else null.
    public static string? SceneRefusal(string target, bool isScene, ScreensFile f, IReadOnlyCollection<string> connectedIds)
    {
        if (!isScene) return null;
        if (target == "all") return ScenesBlockedOnAll(ScreenIdentity.InOrder(f.Screens), connectedIds);
        return f.Screens.FirstOrDefault(s => s.Id == target) is { AllowScenes: false } s ? $"{s.Name} doesn't allow scenes" : null;
    }
}
