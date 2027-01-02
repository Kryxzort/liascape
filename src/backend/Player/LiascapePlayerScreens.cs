using System;
using System.Collections.Generic;
using System.Linq;
using System.Text.Json;
using System.Threading;
using System.Threading.Tasks;
using Liascape.Helpers;
using Liascape.Models;

namespace Liascape.Player;

// One screen as the API shows it (`GET /screens`, WS `screens-changed`). `Part`: which part of one picture across the
// screens it draws (ScreenSpan.Parts), null while it shows a whole one. `Heard`: "Sound from" lets it be heard.
// `Looping`: its own playlist holds what plays (`toggle-loop-current`); never true while it follows All (`AllLooping`).
[Liascape.Web.ApiShape] public sealed record ScreenView(string Id, string Name, string Connector, bool Connected, bool Use, bool Follows,
    string Make, string Model, string Serial, int X, int Y, int Width, int Height, int LogicalWidth, int LogicalHeight,
    string? Fit, int? FpsCap, int? SceneFps, int? Volume, bool Muted, double? Speed, bool AllowScenes, string? Playing, int[]? Part, bool Heard, bool Looping);

// Every screen in the carousel's order (connected or not) and the rules on All. `SoundBy`: the entry of `SoundFrom` that
// says who is heard now, null while the screens show one thing (or nothing has sound).
[Liascape.Web.ApiShape] public sealed record ScreensView(List<ScreenView> Screens, string Keybinds, List<string> SoundFrom, string? SoundBy, string Picked, string? AllPlaying,
    string? ScenesBlockedOnAll, bool KnowsFocus, bool Span, string? SpanFit, bool AllLooping);

// The screens on liascape-player: every output the player has is matched to its setup in `screens.json`
// (`ScreenIdentity.Match`; a new one is added following All), and each output's `group` (`all`, or the screen's id while
// it has its own wallpaper) and `enabled` ("Don't use this screen") are kept to what the setups say. Runs on
// LiascapePlayerMedia's queue: at the first switch of each player process (`Ready`), after every reconnect of the
// events, on `output.added|removed|changed` and after every change of a setup. Only what differs is set, so a player that
// kept its groups across a restart (its snapshot) gets nothing. The parts of one picture across the screens
// (ScreenSpan.cs) go the same way, but for a switch that changes them, which brings them itself (LayoutFor).
// Guard: scripts/test-liascape-player-adapter.sh § "screens: discovery, identity across replug, new screens follow at once, don't use"
public static class LiascapePlayerScreens
{
    // the last sync: each connected screen's connector, each connector's group
    private sealed record Seen(IReadOnlyDictionary<string, string> ConnectorOf, IReadOnlyDictionary<string, string> GroupOf);
    private static volatile Seen _seen = new(new Dictionary<string, string>(), new Dictionary<string, string>());

    // each output's `span` as the player last had it: its last `state`, then what was set
    private static volatile IReadOnlyDictionary<string, double[]?> _laid = new Dictionary<string, double[]?>();

    // who is heard, as the player last said it: the entry that applies (a connector, "all", "loudest"; "" = none) and the
    // connectors heard (null: not said yet, every one)
    private static Tuple<string, HashSet<string>?> _heard = new("", null);

    // `sound.heard {by, heard}` (the event thread: the view goes out off it)
    internal static void Heard(JsonElement e)
    {
        var on = e.TryGetProperty("heard", out var h) && h.ValueKind == JsonValueKind.Array ? h.EnumerateArray().Select(x => x.GetString() ?? "").ToHashSet() : [];
        // a new object each time: a `state` read asked for before it never overwrites it (SyncNow)
        Volatile.Write(ref _heard, new(Str(e, "by"), on));
        _ = Task.Run(Announce);
    }

    // The player's own node in `state.graph`: a node id, not a field of the reply (scripts/check-player-api-schema.py)
    private const string PlayerNode = "player";

    // The user's "Sound from" on the player, when it has another
    private static void PutSoundFrom(LiascapePlayerClient client, JsonElement graph, ScreensFile f, IReadOnlyDictionary<string, string> connectorOf)
    {
        var (order, screens) = ScreenRules.SoundFrom(f, connectorOf);
        var want = new Dictionary<string, object> { ["order"] = order, ["screens"] = screens };
        if (graph.TryGetProperty(PlayerNode, out var p) && p.TryGetProperty("sound_from", out var have)
            && LiascapePlayerMedia.JsonSame(have, JsonSerializer.SerializeToElement(want))) return;
        bool taken = client.TryCall("set", new Dictionary<string, object?> { ["path"] = "player.sound_from", ["value"] = want }, LiascapePlayerClient.QuickMs) != null;
        LiascapePlayerClient.Log($"screens: sound from {string.Join(", ", order)}{(taken ? "" : " not taken")}");
    }

    // the view last announced (WS `screens-changed` goes out only when it changes)
    private static string? _announced;
    private static readonly object _announceLock = new();

    // set by the web layer: the whole view, on every change
    public static Action<ScreensView>? OnChanged;

    private static int _gen = -1;

    // `output.added` events so far, and how many of them the last sync that could put something back had heard
    private static int _came, _cameSeen;

    // An output came (the event thread, ahead of the sync it queues). Unplugged and back between two looks it is in both,
    // the same, yet it missed whatever was set meanwhile. Guard: player-selftest ScreenBackAssertions
    internal static void Came() => Interlocked.Increment(ref _came);

    // `switchFollows`: a switch queued right after it changes who follows All, and brings the parts of one picture itself
    // (LayoutFor): set here, they would move the old picture first
    public static Task Sync(bool switchFollows = false) =>
        LiascapePlayerMedia.QueueSet("screens:sync", () => SyncNow(LiascapePlayerMedia.C, switchFollows: switchFollows));

    // once per player process, from LiascapePlayerMedia.Ready (on the queue's worker; `switchFollows`: it decides what shows)
    internal static void SyncIfNew(LiascapePlayerClient client, bool switchFollows = false)
    {
        if (_gen != client.Generation) SyncNow(client, reconcile: false, switchFollows);
    }

    // The connected screens known in this process (a one-shot CLI run knows none before its first sync): synced once,
    // bounded, when a player runs and none is known yet. `start`: one that doesn't run is started first (a play on one screen
    // follows).
    public static void EnsureSeen(bool start = false)
    {
        if (_seen.ConnectorOf.Count > 0) return;
        bool starts = start && !LiascapePlayerMedia.C.SocketExists;
        if (!starts && !LiascapePlayerMedia.C.SocketExists) return;
        try
        {
            LiascapePlayerMedia.QueueSet("screens:seen", () =>
            {
                if (starts) LiascapePlayerMedia.Ready(SettingsService.Load()); // syncs the screens itself
                else { LiascapePlayerProgram.EndReplaced(); SyncIfNew(LiascapePlayerMedia.C); }
            }).Wait(TimeSpan.FromSeconds(starts ? 10 : 3));
        }
        catch (Exception e) { LiascapePlayerClient.Log($"screens: no first sync ({e.Message})"); }
    }

    // On the queue's worker. `reconcile`: a screen whose outputs changed (replugged, however fast, regrouped) is put back on what its
    // target plays (LiascapePlayerMedia.ReconcileScreens).
    internal static void SyncNow(LiascapePlayerClient client, bool reconcile = true, bool switchFollows = false)
    {
        if (!client.SocketExists) { Announce(); return; }
        int gen = client.Generation;
        JsonElement st;
        var heardThen = Volatile.Read(ref _heard);
        int came = Volatile.Read(ref _came); // before the `state`: one that comes after it is the next sync's
        try { st = client.Call("state", null, LiascapePlayerClient.QuickMs); }
        catch (LiascapePlayerException e) { LiascapePlayerClient.Log($"screens: no state from the player ({e.Message})"); return; }
        PlayerProgram.Meet(st);
        if (!st.TryGetProperty("outputs", out var outs) || outs.ValueKind != JsonValueKind.Array) return;
        var outputs = new List<(SeenOutput Seen, string Group, bool Enabled)>();
        var laid = new Dictionary<string, double[]?>(StringComparer.Ordinal);
        Dictionary<string, string>? detected = null;
        foreach (var o in outs.EnumerateArray())
        {
            if (SeenOf(o) is not { } seen) continue;
            laid[seen.Connector] = SpanOf(o);
            if (seen.Serial.Length == 0 && seen.Make.Length + seen.Model.Length > 0
                && (detected ??= DetectedSerials()).TryGetValue(seen.Connector, out var serial)) seen = seen with { Serial = serial };
            outputs.Add((seen,
                Str(o, "group") is { Length: > 0 } g ? g : "all",
                !o.TryGetProperty("enabled", out var en) || en.ValueKind != JsonValueKind.False));
        }

        var connectorOf = new Dictionary<string, string>(StringComparer.Ordinal);
        ScreensFile f;
        try { f = ScreensService.Update(file => connectorOf = Recognise(file, outputs.Select(o => o.Seen))); }
        catch (Exception e)
        {
            LiascapePlayerClient.Log($"screens: not saved ({e.Message}): groups left as they are");
            if (!PutSceneFps(client, st, new ScreensFile(), connectorOf, laid)) _gen = -1;
            return;
        }

        var used = ScreenRules.InUse(ScreenIdentity.InOrder(f.Screens), connectorOf.Keys.ToList());
        var groupOf = new Dictionary<string, string>(StringComparer.Ordinal);
        var want = new Dictionary<string, (string Group, bool Enabled)>(StringComparer.Ordinal);
        foreach (var s in f.Screens)
            if (connectorOf.TryGetValue(s.Id, out var c))
            {
                var g = s.Follow ? "all" : s.Id;
                groupOf[c] = g;
                want[c] = (g, used.Contains(s.Id));
            }
        // into use first, out of use last: the player refuses to take its last output in use out of use
        int sets = 0;
        bool taken = true; // everything asked for is on the player
        foreach (var (seen, _, enabled) in outputs)
            if (want.TryGetValue(seen.Connector, out var w) && w.Enabled && !enabled) { taken &= Set(client, $"out:{seen.Connector}.enabled", true); sets++; }
        foreach (var (seen, group, _) in outputs)
            if (want.TryGetValue(seen.Connector, out var w) && w.Group != group)
            {
                sets++;
                if (Set(client, $"out:{seen.Connector}.group", w.Group, switchFollows && w.Group == "all")) continue;
                taken = false;
                groupOf[seen.Connector] = group; // it is still there: a switch on the group it should have had reaches nothing
            }
        foreach (var (seen, _, enabled) in outputs)
            if (want.TryGetValue(seen.Connector, out var w) && !w.Enabled && enabled) { taken &= Set(client, $"out:{seen.Connector}.enabled", false); sets++; }
        var before = _seen;
        _seen = new Seen(connectorOf, groupOf);
        _laid = laid;
        // not all taken (a stall, a refusal): the next switch syncs again (SyncIfNew), as the reapply after a stall does.
        // Guard: player-selftest ScreenSyncAssertions
        _gen = taken ? gen : -1;
        if (st.TryGetProperty("graph", out var graph) && graph.ValueKind == JsonValueKind.Object)
        {
            var read = new Tuple<string, HashSet<string>?>(graph.TryGetProperty(PlayerNode, out var pl) ? Str(pl, "sound_by") : "",
                connectorOf.Values.Where(c => !(graph.TryGetProperty($"out:{c}", out var o) && o.TryGetProperty("heard", out var h) && h.ValueKind == JsonValueKind.False)).ToHashSet());
            Interlocked.CompareExchange(ref _heard, read, heardThen); // unless `sound.heard` came meanwhile, which is newer
            PutSoundFrom(client, graph, f, connectorOf);
        }
        bool moved = sets > 0 || came != _cameSeen || before.GroupOf.Count != groupOf.Count
            || groupOf.Any(kv => !before.GroupOf.TryGetValue(kv.Key, out var g) || g != kv.Value);
        if (reconcile) _cameSeen = came;
        int put = LiascapePlayerMedia.Reconciles;
        if (reconcile && moved)
            LiascapePlayerMedia.ReconcileScreens(client, f.Screens.Any(s => !s.Follow), f.Screens.Where(s => !s.Follow && s.Session is { Playlist: false, Paths.Count: > 0 })
                .ToDictionary(s => s.Id, s => (string?)s.Session!.Paths[0], StringComparer.Ordinal));
        bool relaid = !switchFollows && put == LiascapePlayerMedia.Reconciles && PutLayout(client, st, f, connectorOf);
        if (!PutSceneFps(client, st, f, connectorOf, _laid)) _gen = -1;
        if (relaid && !(reconcile && moved)) LiascapePlayerMedia.AssertFits(client, SettingsService.Load());
        if (reconcile && moved) // never at a process's first sync (SyncIfNew): what plays has them, a switch follows
        {
            // a screen that came, went or changed group: its layers' fit, and the screen level of every source (which
            // screen is first, which are their own) and every program's next B
            LiascapePlayerMedia.AssertFits(client, SettingsService.Load());
            LiascapePlayerMedia.ApplyEffective();
        }
        Announce();
    }

    // Each output's scene frame rate (ScreenRules.SceneFps), where the player (`st`, its `state`) has another. → all taken
    // Guards: player-selftest SceneFpsSyncAssertions, adapter IT § "screens: a scene frame rate per screen"
    private static bool PutSceneFps(LiascapePlayerClient client, JsonElement st, ScreensFile f, IReadOnlyDictionary<string, string> connectorOf,
        IReadOnlyDictionary<string, double[]?> laid)
    {
        double? Has(string c) => st.TryGetProperty("graph", out var g) && g.ValueKind == JsonValueKind.Object && g.TryGetProperty($"out:{c}", out var o)
            && o.TryGetProperty("scene_fps", out var v) && v.ValueKind == JsonValueKind.Number ? v.GetDouble() : null;
        bool taken = true;
        foreach (var (c, fps) in ScreenRules.SceneFps(f, laid.Keys, connectorOf, laid.Where(l => l.Value != null).Select(l => l.Key).ToHashSet(StringComparer.Ordinal), SettingsService.Load().SceneFps))
            if (Has(c) != fps) taken &= Set(client, $"out:{c}.scene_fps", fps);
        return taken;
    }

    // the global one changed: with no screen come, gone or regrouped the rates are all there is to set
    internal static void SceneFpsNow(LiascapePlayerClient client)
    {
        if (!client.SocketExists) return; // a new player gets them at its first sync
        if (_seen.ConnectorOf.Count == 0) { SyncNow(client); return; } // which screen is on which output isn't known yet
        JsonElement st;
        try { st = client.Call("state", null, LiascapePlayerClient.QuickMs); }
        catch (LiascapePlayerException e) { LiascapePlayerClient.Log($"screens: no state from the player ({e.Message})"); _gen = -1; return; }
        if (!st.TryGetProperty("outputs", out var outs) || outs.ValueKind != JsonValueKind.Array) return;
        var laid = new Dictionary<string, double[]?>(StringComparer.Ordinal);
        foreach (var o in outs.EnumerateArray()) if (Str(o, "name") is { Length: > 0 } c) laid[c] = SpanOf(o);
        if (!PutSceneFps(client, st, ScreensService.Load(), _seen.ConnectorOf, laid)) _gen = -1;
    }

    // an output's part in the player's `state`, null for a whole picture
    private static double[]? SpanOf(JsonElement o) =>
        o.TryGetProperty("span", out var sp) && sp.ValueKind == JsonValueKind.Array ? sp.EnumerateArray().Select(v => v.GetDouble()).ToArray() : null;

    // ---- one picture across the screens (ScreenSpan.cs) --------------------------------------------------------------
    // The parts that differ from the player's, all in one request so no frame shows half a layout. → whether any was set.
    // A switch that brings another layout is on its way (in `st`, a `state` read): its picture comes in the parts it brings
    // and its start syncs again, so only what was rearranged since goes out, every part of it. The player gives them to that
    // switch (`with`) and leaves the old picture where it is. Guard: player-selftest ScreenLayoutAssertions
    private static bool PutLayout(LiascapePlayerClient client, JsonElement st, ScreensFile f, IReadOnlyDictionary<string, string> connectorOf)
    {
        var laid = _laid;
        var parts = ScreenSpan.Parts(f, connectorOf);
        bool waits = LiascapePlayerMedia.LayoutWaits(st, out var corr, out var brings);
        if (waits && ScreenSpan.Same(brings, parts)) return false;
        var diff = waits ? parts : parts.Where(p => !ScreenSpan.Same(laid.GetValueOrDefault(p.Key), p.Value))
            .ToDictionary(p => p.Key, p => p.Value, StringComparer.Ordinal);
        if (diff.Count == 0) return false;
        var res = client.TryCall("outputs.span", new Dictionary<string, object?> { ["spans"] = diff }, LiascapePlayerClient.QuickMs);
        bool taken = res != null;
        // numbered: the log drops a line like one of the last 10 s, and the adapter IT counts these
        LiascapePlayerClient.Log($"screens: outputs.span {JsonSerializer.Serialize(diff)}{(taken ? "" : " not taken")} (#{++_layoutsPut})");
        if (!taken) return false;
        // the switch that waits brings these now, whether they are set already or come with it
        var with = Str(res!.Value, "with");
        if ((with.Length > 0 ? with : corr) is { Length: > 0 } c1) LiascapePlayerMedia.LayoutSent(c1, parts);
        if (with.Length > 0) return false;
        var now = laid.ToDictionary(p => p.Key, p => p.Value, StringComparer.Ordinal);
        foreach (var (c, part) in diff) now[c] = part?.Select(v => (double)v).ToArray();
        _laid = now;
        return true;
    }

    private static int _layoutsPut;

    // whether these are the parts the player has
    internal static bool IsLaid(IReadOnlyDictionary<string, int[]?> parts)
    {
        var laid = _laid;
        return parts.All(p => ScreenSpan.Same(laid.GetValueOrDefault(p.Key), p.Value));
    }

    // What a switch on `target` says of the layout: every screen's part, the ones staying in the picture as it shrinks or
    // grows too, and the fit of its own screens. Set beside the switch, the old picture would move first. null: no screen
    // has a part, nor will, also not by a switch still to show: this one overrules its parts only by naming them.
    // Guards: player-selftest ScreenLayoutAssertions, adapter IT § "screens: one picture across the screens"
    internal static (Dictionary<string, int[]?> Spans, string? Fit)? LayoutFor(string target, string globalFit)
    {
        var connected = _seen.ConnectorOf;
        if (connected.Count == 0) return null;
        var f = ScreensService.Load();
        var parts = ScreenSpan.Parts(f, connected);
        if (parts.Values.All(p => p == null) && _laid.Values.All(p => p == null) && !LiascapePlayerMedia.PartsToCome) return null;
        // `fit` is one word for all the switch's outputs: followers that show whole pictures by fits of their own keep them
        var fits = ConnectorsOf(target).Select(c => ScreenSpan.FitOf(c, f, parts, connected, globalFit)).Distinct().ToList();
        return (parts, fits.Count == 1 ? fits[0] : null);
    }

    // Each connected output's fit, null while its part is still to change: a coming switch changes both at once.
    internal static Dictionary<string, string?> Fits(string globalFit)
    {
        var (connected, laid) = (_seen.ConnectorOf, _laid);
        if (connected.Count == 0) return [];
        var f = ScreensService.Load();
        var parts = ScreenSpan.Parts(f, connected);
        return connected.Values.Distinct().ToDictionary(c => c, c => ScreenSpan.Same(laid.GetValueOrDefault(c), parts[c])
            ? ScreenSpan.FitOf(c, f, parts, connected, globalFit) : null, StringComparer.Ordinal);
    }

    // One output of the player's `state`, its serial from its description; null for one without a name.
    internal static SeenOutput? SeenOf(JsonElement o)
    {
        var name = Str(o, "name");
        if (name.Length == 0) return null;
        var (make, model) = (Str(o, "make"), Str(o, "model"));
        return new SeenOutput(name, make, model, ScreenIdentity.SerialFrom(Str(o, "description"), make, model, name),
            Int(o, "x"), Int(o, "y"), Int(o, "width"), Int(o, "height"), Int(o, "logical_width"), Int(o, "logical_height"));
    }

    // Each output matched to its setup in `file` (a new one added, following All), which gets what the output says of itself.
    // → the connected screens: id → connector
    internal static Dictionary<string, string> Recognise(ScreensFile file, IEnumerable<SeenOutput> outputs)
    {
        var connectorOf = new Dictionary<string, string>(StringComparer.Ordinal);
        var taken = new HashSet<string>(StringComparer.Ordinal);
        // a reported serial first: an output without one must not take, by connector, the setup another output's serial names
        foreach (var seen in outputs.OrderBy(o => o.Serial.Length == 0))
        {
            var s = ScreenIdentity.Match(file.Screens, seen, taken);
            if (s == null)
            {
                s = new ScreenSetup
                {
                    Id = "s" + file.NextId++,
                    Name = ScreenIdentity.DefaultName(seen, file.Screens.Select(x => x.Name)),
                    X = seen.X, Y = seen.Y,
                };
                file.Screens.Add(s);
            }
            else if (!s.Arranged) { s.X = seen.X; s.Y = seen.Y; }
            s.Make = seen.Make; s.Model = seen.Model; s.Connector = seen.Connector;
            if (seen.Serial.Length > 0) s.Serial = seen.Serial;
            s.Width = seen.Width; s.Height = seen.Height;
            s.LogicalWidth = seen.LogicalWidth; s.LogicalHeight = seen.LogicalHeight;
            taken.Add(s.Id);
            connectorOf[s.Id] = seen.Connector;
        }
        return connectorOf;
    }

    // → whether the player took it; logged either way: a sync after a reconnect that sets nothing is how a test sees the
    // groups survived
    // `switchFollows` (a group): All takes the screen back with a switch, so it keeps its picture until that starts; joining
    // at once, it would show All's old wallpaper in between. Guards: player-selftest ScreenLayoutAssertions, adapter IT
    // § "screens: apply on a screen (most recent wins)"
    private static bool Set(LiascapePlayerClient client, string path, object value, bool switchFollows = false)
    {
        var args = new Dictionary<string, object?> { ["path"] = path, ["value"] = value };
        if (switchFollows) args["switch_follows"] = true;
        bool taken = client.TryCall("set", args, LiascapePlayerClient.QuickMs) != null;
        LiascapePlayerClient.Log($"screens: set {path} = {value}{(taken ? "" : " not taken")}");
        return taken;
    }

    // "all" or a screen's id: the output group a connector is in, from the last sync ("all" for one not seen)
    public static string GroupOf(string connector) => _seen.GroupOf.TryGetValue(connector, out var g) ? g : "all";

    // the connected outputs of a target ("all" = every output following All)
    public static IReadOnlyList<string> ConnectorsOf(string target)
    {
        var seen = _seen;
        return seen.GroupOf.Where(kv => kv.Value == target).Select(kv => kv.Key).OrderBy(c => c, StringComparer.Ordinal).ToList();
    }

    // the connected screens' ids → their connectors, from the last sync
    public static IReadOnlyDictionary<string, string> Connected => _seen.ConnectorOf;
    public static IReadOnlyCollection<string> ConnectedIds => _seen.ConnectorOf.Keys.ToList();

    // the player alias of a target's outputs: every output in use of its group
    public static string Alias(string target) => "outs:" + (string.IsNullOrEmpty(target) ? "all" : target);

    // The target a switch on `outputs` (`out:<c>` ids or connectors) was for: their group when they share one, else "all"
    // (a request across groups, `out:*`, or outputs not seen yet). Pure. Guard: player-selftest ScreenTargetAssertions
    public static string TargetOf(IReadOnlyList<string> outputs, IReadOnlyDictionary<string, string> groupOf)
    {
        string? t = null;
        foreach (var o in outputs)
        {
            var c = o.StartsWith("out:", StringComparison.Ordinal) ? o[4..] : o;
            if (!groupOf.TryGetValue(c, out var g)) return "all";
            if (t != null && t != g) return "all";
            t = g;
        }
        return t ?? "all";
    }

    public static string TargetOf(IReadOnlyList<string> outputs) => TargetOf(outputs, _seen.GroupOf);

    // the connected screens that have their own wallpaper (their ids), from the last sync
    public static IReadOnlyList<string> OwnTargets() =>
        _seen.GroupOf.Values.Where(g => g != "all").Distinct().OrderBy(g => g, StringComparer.Ordinal).ToList();

    public static ScreensView View()
    {
        var f = ScreensService.Load();
        var seen = _seen;
        var (by, heard) = Volatile.Read(ref _heard);
        // what each target shows: a follower shows All's, an own screen its own, a screen not connected nothing
        var shown = LiascapePlayerMedia.ShownByTarget();
        var parts = ScreenSpan.Parts(f, seen.ConnectorOf);
        string? allPlaying = shown.TryGetValue("all", out var ap) ? ap : null;
        var list = ScreenIdentity.InOrder(f.Screens).Select(s =>
        {
            bool connected = seen.ConnectorOf.TryGetValue(s.Id, out var c);
            string? playing = !connected ? null : seen.GroupOf.TryGetValue(c!, out var g) && shown.TryGetValue(g, out var p) ? p : null;
            return new ScreenView(s.Id, s.Name, connected ? c! : s.Connector, connected, s.Use, s.Follow, s.Make, s.Model, s.Serial,
                s.X, s.Y, s.Width, s.Height, s.LogicalWidth, s.LogicalHeight, s.Fit, s.FpsCap, s.SceneFps, s.Volume, s.Muted, s.Speed, s.AllowScenes, playing,
                connected ? parts.GetValueOrDefault(c!) : null, !connected || heard == null || heard.Contains(c!),
                !s.Follow && PlayerProgram.For(s.Id).Looping);
        }).ToList();
        string? soundBy = by.Length == 0 ? null : by is ScreenRules.AllSound or ScreenRules.Loudest ? by : seen.ConnectorOf.FirstOrDefault(kv => kv.Value == by).Key;
        return new ScreensView(list, f.Keybinds, f.SoundFrom, soundBy, f.Picked, allPlaying,
            ScreenRules.ScenesBlockedOnAll(ScreenIdentity.InOrder(f.Screens), seen.ConnectorOf.Keys.ToList()),
            FocusedOutput.Known, f.Span, f.SpanFit, PlayerProgram.All.Looping);
    }

    // WS `screens-changed` with the whole view, when it differs from the one last sent
    private const int AnnounceTries = 3, AnnounceLaterMs = 200;
    private static int _announceLater; // 1: a later try waits
    public static void Announce()
    {
        lock (_announceLock) // read and sent as one, so an older view never goes out after a newer one
            for (int i = 0; i < AnnounceTries; i++)
                if (Announced()) return;
        // wallpapers keep switching while it is read: again a little later and off this thread, which may be the ordered
        // worker's (SyncNow): every switch, setting and stop waits behind it. Guard: player-selftest ScreenSyncAssertions
        if (System.Threading.Interlocked.Exchange(ref _announceLater, 1) == 0)
            _ = Task.Run(async () =>
            {
                await Task.Delay(AnnounceLaterMs);
                Volatile.Write(ref _announceLater, 0);
                Announce();
            });
    }

    // (under `_announceLock`) What plays is in the view too: one read before a switch and sent after that switch's
    // `wallpaper-changed` would put the old wallpaper back on every page, so it isn't sent: false. Guard: probe-screens
    // screens:status:loopEnds
    private static bool Announced()
    {
        int since = PlayerHelper.WallpaperAnnouncements;
        var v = View();
        var json = JsonSerializer.Serialize(v);
        return PlayerHelper.IfNoneAnnounced(since, () =>
        {
            if (json == _announced) return;
            _announced = json;
            try { OnChanged?.Invoke(v); }
            catch (Exception e) { LiascapePlayerClient.Log($"screens-changed threw: {e.Message}"); }
        });
    }

    // ---- serials the compositor reports outside wl_output (hyprctl / swaymsg / wlr-randr) ----------------------------
    // Read off the queue, at most every 30 s, and only while an output's description names none; a new answer that
    // finds a serial queues a sync.
    private static Dictionary<string, string> _detected = new(StringComparer.Ordinal);
    private static DateTime _detectedAt = DateTime.MinValue;
    private static int _detecting;

    private static Dictionary<string, string> DetectedSerials()
    {
        if (DateTime.UtcNow - _detectedAt > TimeSpan.FromSeconds(30) && System.Threading.Interlocked.Exchange(ref _detecting, 1) == 0)
        {
            _detectedAt = DateTime.UtcNow;
            _ = Task.Run(async () =>
            {
                try
                {
                    var found = (await MonitorDetector.DetectAsync())
                        .Where(m => !string.IsNullOrWhiteSpace(m.Serial) && !string.IsNullOrWhiteSpace(m.Name))
                        .GroupBy(m => LiascapePlayerMedia.OutputName(m.Name))
                        .ToDictionary(g => g.Key, g => g.First().Serial.Trim(), StringComparer.Ordinal);
                    var old = _detected;
                    _detected = found;
                    if (found.Any(kv => !old.TryGetValue(kv.Key, out var s) || s != kv.Value)) _ = Sync();
                }
                catch (Exception e) { LiascapePlayerClient.Log($"screens: monitor detection failed ({e.Message})"); }
                finally { System.Threading.Interlocked.Exchange(ref _detecting, 0); }
            });
        }
        return new Dictionary<string, string>(_detected, StringComparer.Ordinal);
    }

    private static string Str(JsonElement e, string name) =>
        e.TryGetProperty(name, out var v) && v.ValueKind == JsonValueKind.String ? v.GetString() ?? "" : "";

    private static int Int(JsonElement e, string name) =>
        e.TryGetProperty(name, out var v) && v.ValueKind == JsonValueKind.Number && v.TryGetDouble(out var d) ? (int)Math.Round(d) : 0;
}
