using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.IO;
using System.Linq;
using System.Net.Sockets;
using System.Text.Json;
using System.Threading;
using System.Threading.Tasks;
using Liascape.Helpers;
using Liascape.Models;

namespace Liascape.Player;

// Hidden `liascape player-selftest`: MpvPropertyMap + stream-ownership assertions, then a
// protocol round-trip against a PRIVATE `liascape-player serve --headless --clock stepped --ao null`
// (temp XDG_RUNTIME_DIR/XDG_STATE_HOME + its own socket, killed at the end). It never touches a
// real running player: the shared client is pointed at the temp socket and never auto-spawns.
// Prints `PASS` or `FAIL <reasons>`, exit 0/1.
public static class LiascapePlayerSelfTest
{
    // `only`: the assertions of that name alone (`player-selftest EndedWithoutPlayerAssertions`); those with a stand-in player
    // then need no liascape-player
    public static int Run(string? only = null)
    {
        var fails = new List<string>();
        // its own home, before anything reads a path (AppDirs and the caches under HOME ask at each use): the settings,
        // screens, library, caches and logs it reads or writes are never the user's. The socket too: between two fake
        // players the shared client is on the default one, a running player's
        var workshop = Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.UserProfile), ".local/share/Steam/steamapps/workshop/content/431960");
        var home = Directory.CreateTempSubdirectory("lsp-home-").FullName;
        foreach (var (name, dir) in new[] { ("HOME", ""), ("XDG_CONFIG_HOME", ".config"), ("XDG_DATA_HOME", ".local/share"),
                     ("XDG_STATE_HOME", ".local/state"), ("XDG_CACHE_HOME", ".cache") })
            Environment.SetEnvironmentVariable(name, Directory.CreateDirectory(Path.Combine(home, dir)).FullName);
        Environment.SetEnvironmentVariable("LIASCAPE_PLAYER_SOCKET", Path.Combine(home, "none.sock"));
        // a screen sync asks the session's compositor for the focus and its monitors: never the desktop's own from here
        Environment.SetEnvironmentVariable("XDG_RUNTIME_DIR", Directory.CreateDirectory(Path.Combine(home, "rt")).FullName);
        foreach (var session in new[] { "HYPRLAND_INSTANCE_SIGNATURE", "SWAYSOCK" }) Environment.SetEnvironmentVariable(session, null);
        if (!AppDirs.Config.StartsWith(home, StringComparison.Ordinal) || !LibraryStore.Root.StartsWith(home, StringComparison.Ordinal)
            || !LiascapePlayerClient.DefaultSocketPath().StartsWith(home, StringComparison.Ordinal))
        {
            Console.WriteLine($"FAIL not run: {AppDirs.Config}, {LibraryStore.Root} or {LiascapePlayerClient.DefaultSocketPath()} is not under its own home {home}");
            return 1;
        }
        try
        {
            if (only != null)
            {
                Directory.CreateDirectory(Path.GetDirectoryName(PlaylistMoves.FilePath)!); // the sections before it make this one
                if (typeof(LiascapePlayerSelfTest).GetMethod(only, System.Reflection.BindingFlags.NonPublic | System.Reflection.BindingFlags.Static,
                        [typeof(List<string>)]) is not { } one) fails.Add($"no assertions named {only}");
                else one.Invoke(null, [fails]);
                return Said(fails);
            }
            MapAssertions(fails);
            OwnershipAssertions(fails);
            SceneSkipAssertions(fails);
            SceneAdapterAssertions(fails);
            TransitionDurationAssertions(fails);
            FeatureHealthAssertions(fails);
            KeptEntryCrashAssertions(fails);
            FileAwayAssertions(fails);
            ScenePropertyAssertions(fails, workshop);
            SceneFileAssertions(fails);
            PresetAssertions(fails);
            PlayLimitAssertions(fails);
            ProgramSpecAssertions(fails);
            ProgramChangeAssertions(fails);
            ScreenIdentityAssertions(fails);
            ScreenTargetAssertions(fails);
            ScreenLevelAssertions(fails);
            ItemPlaceAssertions(fails);
            ScreenSpanAssertions(fails);
            ScreenSceneFpsAssertions(fails);
            ScreenTargetResolveAssertions(fails);
            FocusedOutputAssertions(fails);
            ScreenTargetEnterAssertions(fails);
            PlayerStateAssertions(fails);
            OutboxAckAssertions(fails);
            OutboxDrainAssertions(fails);
            StaleThroughWrapperAssertions(fails);
            BinaryResolutionAssertions(fails);
            StartupGraceAssertions(fails);
            StartArgsAssertions(fails);
            RendererLatchAssertions(fails);
            UnheardPlaySwitchAssertions(fails);
            ProgramCommandAssertions(fails);
            SceneOptionAssertions(fails);
            StepEachAssertions(fails);
            ScreenSyncAssertions(fails);
            ScreenBackAssertions(fails);
            SceneFpsSyncAssertions(fails);
            ScreenLayoutAssertions(fails);
            StopScopeAssertions(fails);
            VramHelloRaceAssertions(fails);
            RestartedSettingsAssertions(fails);
            EndedWithoutPlayerAssertions(fails);
            ReplacedRotationAssertions(fails);
            PlaylistMoveAssertions(fails);
            PauseToggleAssertions(fails);
            AudioMonitorAssertions(fails);
            HoldReadAssertions(fails);
            CutWindowAssertions(fails); // (its restart leaves the adapter on a process 2)
            if (fails.Count == 0) QueueDepthAssertions(fails);
            if (fails.Count == 0) VramCapRaceAssertions(fails);
            if (fails.Count == 0) VramLearnAssertions(fails);
            if (fails.Count == 0) RoundTrip(fails);
        }
        catch (Exception thrown)
        {
            var e = (thrown as System.Reflection.TargetInvocationException)?.InnerException ?? thrown; // `only`'s own
            fails.Add($"{e.GetType().Name}: {e.Message}");
        }
        finally { try { Directory.Delete(home, true); } catch { } }
        return Said(fails);
    }

    private static int Said(List<string> fails)
    {
        Console.WriteLine(fails.Count == 0 ? "PASS" : "FAIL " + string.Join("; ", fails));
        return fails.Count == 0 ? 0 : 1;
    }

    // ---- screens: the target a switch on some outputs was for, a target's player alias ---------------------------------
    // `--screen` and the keybind reach (Web/ScreenOps.cs ScreenTarget.Resolve)
    private static void ScreenTargetResolveAssertions(List<string> fails)
    {
        var f = new ScreensFile
        {
            Screens =
            [
                new ScreenSetup { Id = "s1", Name = "Left", Connector = "VIRTUAL-1" },
                new ScreenSetup { Id = "s2", Name = "Right", Connector = "VIRTUAL-2", X = 1920 },
            ],
        };
        string[] both = ["s1", "s2"];
        void Want(string what, (string? T, string? E) got, string? target, string? error = null)
        {
            if (got.T != target || got.E != error) fails.Add($"--screen: {what} → ({got.T}, {got.E}), want ({target}, {error})");
        }
        // only an answer that decides is worth a key's wait
        FocusedOutput.Answer NotAsked() { fails.Add("--screen: the compositor asked where its answer decides nothing"); return new(null, "?"); }
        FocusedOutput.Answer Right() => new(new SeenOutput("VIRTUAL-2", "", "", "", 0, 0, 0, 0, 0, 0));
        FocusedOutput.Answer Other() => new(new SeenOutput("DP-9", "", "", "", 0, 0, 0, 0, 0, 0));
        FocusedOutput.Answer Silent() => new(null, "Sway didn't answer");
        Want("no --screen, keybinds all", Liascape.Web.ScreenTarget.Resolve(null, f, both, NotAsked), "all");
        f.Keybinds = "picked"; f.Picked = "s2";
        Want("no --screen, keybinds picked", Liascape.Web.ScreenTarget.Resolve(null, f, both, NotAsked), "s2");
        Want("no --screen, the picked screen gone", Liascape.Web.ScreenTarget.Resolve(null, f, ["s1"], NotAsked), "all");
        Want("all", Liascape.Web.ScreenTarget.Resolve("ALL", f, both, NotAsked), "all");
        Want("a name, any case", Liascape.Web.ScreenTarget.Resolve("right", f, both, NotAsked), "s2");
        Want("a connector", Liascape.Web.ScreenTarget.Resolve("VIRTUAL-2", f, both, NotAsked), "s2");
        Want("an id", Liascape.Web.ScreenTarget.Resolve("s1", f, both, NotAsked), "s1");
        Want("nope", Liascape.Web.ScreenTarget.Resolve("nope", f, both, NotAsked), null, "no screen \"nope\" (screens: Left (VIRTUAL-1), Right (VIRTUAL-2))");
        const string silent = "can't tell which screen has the focus: Sway didn't answer";
        Want("focused", Liascape.Web.ScreenTarget.Resolve("Focused", f, both, Right), "s2");
        Want("focused, no answer", Liascape.Web.ScreenTarget.Resolve("focused", f, both, Silent), null, silent);
        Want("focused, another output", Liascape.Web.ScreenTarget.Resolve("focused", f, both, Other), null,
            "the screen with the focus, DP-9, isn't one Liascape uses (screens: Left (VIRTUAL-1), Right (VIRTUAL-2))");
        f.Keybinds = "focused";
        Want("no --screen, keybinds focused", Liascape.Web.ScreenTarget.Resolve(null, f, both, Right), "s2");
        Want("no --screen, keybinds focused, no answer", Liascape.Web.ScreenTarget.Resolve(null, f, both, Silent), "all");
        Want("no --screen, keybinds focused, another output", Liascape.Web.ScreenTarget.Resolve(null, f, both, Other), "all");
        Want("a named screen over keybinds focused", Liascape.Web.ScreenTarget.Resolve("Left", f, both, NotAsked), "s1");
        f.Screens[1].Use = false;
        Want("no --screen, the focused screen not in use", Liascape.Web.ScreenTarget.Resolve(null, f, both, Right), "all");
        Want("focused, that screen not in use", Liascape.Web.ScreenTarget.Resolve("focused", f, both, Right), null,
            "the screen with the focus, VIRTUAL-2, isn't one Liascape uses (screens: Left (VIRTUAL-1))");
    }

    // a stand-in compositor on a socket of its own: reads one request, answers in two parts and closes
    private sealed class FakeCompositor : IDisposable
    {
        private readonly Socket _l = new(AddressFamily.Unix, SocketType.Stream, ProtocolType.Unspecified);
        private volatile bool _done;
        public volatile byte[]? Asked;

        // `stallMs`: the wait between the answer's halves
        public FakeCompositor(string path, byte[] answer, int stallMs = 0)
        {
            Directory.CreateDirectory(Path.GetDirectoryName(path)!);
            _l.Bind(new UnixDomainSocketEndPoint(path));
            _l.Listen(4);
            new Thread(() =>
            {
                while (!_done)
                {
                    try
                    {
                        using var c = _l.Accept();
                        var b = new byte[64];
                        Asked = b[..c.Receive(b)];
                        c.Send(answer[..(answer.Length / 2)]);
                        Thread.Sleep(stallMs);
                        c.Send(answer[(answer.Length / 2)..]);
                    }
                    catch (ObjectDisposedException) { return; }
                    catch (SocketException) { } // the asker gave up, or Dispose
                }
            }) { IsBackground = true }.Start();
        }

        public void Dispose() { _done = true; _l.Dispose(); }
    }

    // The compositor's answer to "which output has the focus" (Helpers/FocusedOutput.cs) over stand-in sockets: Hyprland's
    // and Sway's own framing, one that hangs, one that talks nonsense, one that has ended; which sockets are asked.
    private static void FocusedOutputAssertions(List<string> fails)
    {
        var dir = Directory.CreateTempSubdirectory("lsp-foc-").FullName;
        try
        {
            const string outputs = """
                [{"name":"DP-1","make":"Acme","model":"X1","serial":"SN1","focused":false},
                 {"name":"DP-2","make":"Acme","model":"X1","serial":"SN2","focused":true}]
                """;
            byte[] Text(string s) => System.Text.Encoding.UTF8.GetBytes(s);
            byte[] SwayMsg(string s) => [.. Text("i3-ipc"), .. BitConverter.GetBytes((uint)Text(s).Length), .. BitConverter.GetBytes(3u), .. Text(s)];
            string Sock(string name) => Path.Combine(dir, name + ".sock");
            var limit = TimeSpan.FromSeconds(10); // where the answer is what counts, not its time
            void Want(string what, FocusedOutput.Answer got, string? connector, string? why = null)
            {
                if (got.Output?.Connector != connector || got.Why != why) fails.Add($"focused output: {what} → {got}, want {connector ?? why}");
            }

            string hy = Sock("hy"), sw = Sock("sw"), junk = Sock("junk"), swJunk = Sock("swjunk"), gone = Sock("gone"), slow = Sock("slow"), none = Sock("none");
            using var hyprland = new FakeCompositor(hy, Text(outputs));
            using var sway = new FakeCompositor(sw, SwayMsg(outputs));
            using var broken = new FakeCompositor(junk, Text("unknown request"));
            using var brokenSway = new FakeCompositor(swJunk, Text("HTTP/1.1 400 Bad Request\r\n\r\n"));
            using var hung = new FakeCompositor(slow, Text(outputs), stallMs: 3000);
            using var unfocused = new FakeCompositor(none, Text(outputs.Replace("true", "false")));
            File.WriteAllText(gone, ""); // nothing listens

            var fromHyprland = FocusedOutput.Ask([new(false, hy)], limit);
            Want("Hyprland", fromHyprland, "DP-2");
            if (fromHyprland.Output is not { Make: "Acme", Model: "X1", Serial: "SN2" }) fails.Add($"focused output: Hyprland's monitor → {fromHyprland.Output}");
            if (hyprland.Asked is not { } hyAsked || !hyAsked.SequenceEqual(Text("j/monitors"))) fails.Add("focused output: Hyprland is asked j/monitors");
            var fromSway = FocusedOutput.Ask([new(true, sw)], limit);
            Want("Sway", fromSway, "DP-2");
            if (fromSway.Output is not { Make: "Acme", Model: "X1", Serial: "SN2" }) fails.Add($"focused output: Sway's monitor → {fromSway.Output}");
            if (sway.Asked is not { } swAsked || !swAsked.SequenceEqual(SwayMsg(""))) fails.Add("focused output: Sway is asked GET_OUTPUTS");
            Want("no Hyprland answer", FocusedOutput.Ask([new(false, junk)], limit), null, "Hyprland didn't answer");
            Want("no Sway answer", FocusedOutput.Ask([new(true, swJunk)], limit), null, "Sway didn't answer");
            Want("no output has it", FocusedOutput.Ask([new(false, none)], limit), null, "Hyprland says no screen has it");
            Want("neither runs", FocusedOutput.Ask([], limit), null, "only Hyprland and Sway say so, and neither runs here");
            Want("one that ended, one that talks nonsense, then Sway", FocusedOutput.Ask([new(false, gone), new(false, junk), new(true, sw)], limit), "DP-2");
            var sinceAsked = Stopwatch.StartNew();
            Want("one that hangs", FocusedOutput.Ask([new(false, slow), new(true, sw)], TimeSpan.FromMilliseconds(200)), null, "Hyprland didn't answer within 200 ms");
            if (sinceAsked.ElapsedMilliseconds > 2000) fails.Add($"focused output: one that hangs held the key {sinceAsked.ElapsedMilliseconds} ms");

            // the press's session first, then this process's, then what runs here; a signature is one folder's name
            string rt = Path.Combine(dir, "rt"), swayLive = Path.Combine(rt, "sway-ipc.1000.7.sock");
            string Hy(string sig) => Path.Combine(rt, "hypr", sig, ".socket.sock");
            var live = Hy("live");
            using var running = new FakeCompositor(live, Text(outputs));
            using var runningSway = new FakeCompositor(swayLive, SwayMsg(outputs));
            void Order(string what, FocusedOutput.Session? pressed, FocusedOutput.Session? own, params string[] want)
            {
                var got = FocusedOutput.Sockets(pressed, own, rt).Select(i => i.Path).ToList();
                if (!got.SequenceEqual(want)) fails.Add($"focused output: {what} asks {string.Join(", ", got)}, want {string.Join(", ", want)}");
            }
            Order("no session named", null, null, live, swayLive);
            Order("a press from another session than serve's", new("new"), new("old", "/old.sock"), Hy("new"), Hy("old"), "/old.sock", live, swayLive);
            Order("a press from Sway", new("", swayLive), null, swayLive, live);
            Order("a signature that is a path", new("../../x"), new(".."), live, swayLive);
        }
        finally { try { Directory.Delete(dir, true); } catch { } }
    }

    // the quick switcher's Enter by the "Keybinds act on" rule (Web/ScreenOps.cs ScreenTarget.ForEnter): two monitors of one
    // model, told apart by serial
    private static void ScreenTargetEnterAssertions(List<string> fails)
    {
        ScreenSetup X1(string id, string serial, string conn) => new() { Id = id, Name = id, Make = "Acme", Model = "X1", Serial = serial, Connector = conn };
        SeenOutput On(string conn, string serial) => new(conn, "Acme", "X1", serial, 0, 0, 1920, 1080, 1920, 1080);
        var f = new ScreensFile { Screens = [X1("s1", "SN1", "DP-1"), X1("s2", "SN2", "DP-2")] };
        string[] both = ["s1", "s2"];
        void Want(string what, SeenOutput? opened, IReadOnlyCollection<string> connected, string want)
        {
            var got = Liascape.Web.ScreenTarget.ForEnter(opened, f, connected);
            if (got != want) fails.Add($"switcher Enter: {what} → {got}, want {want}");
        }
        Want("keybinds all", On("DP-2", "SN2"), both, "all");
        f.Keybinds = "focused";
        Want("the screen it opened on", On("DP-2", "SN2"), both, "s2");
        Want("the cables swapped since: the same monitor", On("DP-1", "SN2"), both, "s2");
        Want("no serial: by connector", On("DP-2", ""), both, "s2");
        Want("another monitor", new SeenOutput("DP-2", "Other", "Y", "", 0, 0, 1, 1, 1, 1), both, "all");
        Want("no screen named", null, both, "all");
        Want("unplugged since", On("DP-2", "SN2"), ["s1"], "all");
        Want("the only screen, following All", On("DP-1", "SN1"), ["s1"], "all");
        f.Screens[0].Follow = false;
        Want("the only screen, its own wallpaper", On("DP-1", "SN1"), ["s1"], "s1");
        f.Screens[1].Use = false;
        Want("not in use", On("DP-2", "SN2"), both, "all");
        f.Screens[1].Use = true;
        f.Keybinds = "picked"; f.Picked = "s1";
        Want("the one picked in the app", On("DP-2", "SN2"), both, "s1");
        f.Picked = "all";
        Want("All picked in the app", On("DP-2", "SN2"), both, "all");
        f.Keybinds = "focused";
        ScreensService.Normalize(f);
        if (f.Keybinds != "focused") fails.Add($"screens: Normalize keeps \"focused\", not {f.Keybinds}");
        if (Liascape.Web.SwitcherOps.OpenedOn.Parse("{\"connector\":\"DP-2\",\"make\":\"Acme\",\"model\":\"X1\",\"description\":\"Acme X1 SN2 (DP-2)\"}")?.Seen()
            is not { Connector: "DP-2", Make: "Acme", Model: "X1", Serial: "SN2" }) fails.Add("switcher Enter: --opened-on's JSON → the monitor and its serial");
        if (Liascape.Web.SwitcherOps.OpenedOn.Parse("nope") != null || Liascape.Web.SwitcherOps.OpenedOn.Parse("{}")?.Seen() != null)
            fails.Add("switcher Enter: --opened-on naming no output → none");
    }

    // the quick switcher's one read of the player (PlayerState): the connected screens, what each target shows and its rotation
    private static void PlayerStateAssertions(List<string> fails)
    {
        void Same(string what, object? got, object? want)
        {
            if (JsonSerializer.Serialize(got) is var g && JsonSerializer.Serialize(want) is var w && g != w) fails.Add($"player state: {what} → {g}, want {w}");
        }
        using var doc = JsonDocument.Parse("""
            {"outputs": [
               {"name": "DP-1", "make": "Acme", "model": "X1", "description": "Acme X1 SN1 (DP-1)", "pending": null},
               {"name": "DP-2", "make": "Acme", "model": "X1", "description": "Acme X1 SN2 (DP-2)", "pending": null},
               {"name": "DP-3", "make": "Acme", "model": "X1", "description": "Acme X1 SN3 (DP-3)", "pending": "src9"},
               {"name": "DP-4", "make": "Other", "model": "Y", "description": "", "pending": null}],
             "graph": {
               "lay:DP-1:main": {"kind": "layer", "content": ""},
               "lay:DP-2:main": {"kind": "layer", "content": "fx1"},
               "lay:DP-3:main": {"kind": "layer", "content": ""},
               "lay:DP-4:main": {"kind": "layer", "content": "src2"},
               "fx1": {"kind": "effect", "from": "src2", "to": "src1"},
               "src1": {"kind": "source", "path": "/one"}, "src2": {"kind": "source", "path": "/two"}, "src9": {"kind": "source", "path": "/nine"}},
             "programs": [
               {"id": "prog:main", "path": "/two", "history": ["/zero", "/two", "/one"], "history_index": 1, "upcoming": ["/one"], "order": ["/zero", "/two", "/one"]},
               {"id": "prog:s2", "path": "/one", "history": ["/one"], "history_index": 0, "upcoming": [], "order": ["/one"]},
               {"id": "prog:s3", "path": null, "history": [], "history_index": 0, "upcoming": [], "order": []}]}
            """);
        var st = new PlayerState(doc.RootElement);
        // SN2 last seen on DP-1's port, SN1 on DP-2's: by serial; DP-4 is new
        var f = new ScreensFile { NextId = 4, Screens = [
            new() { Id = "s1", Name = "A", Make = "Acme", Model = "X1", Serial = "SN1", Connector = "DP-2" },
            new() { Id = "s2", Name = "B", Make = "Acme", Model = "X1", Serial = "SN2", Connector = "DP-1" },
            new() { Id = "s3", Name = "C", Make = "Acme", Model = "Z", Serial = "SN9", Connector = "DP-9" }] };
        Same("the connected screens", st.Connected(f), new Dictionary<string, string> { ["s1"] = "DP-1", ["s2"] = "DP-2", ["s4"] = "DP-3", ["s5"] = "DP-4" });
        Same("…a new one follows All", f.Screens.Where(s => s.Id is "s4" or "s5").Select(s => s.Follow), new[] { true, true });
        Same("a screen mid-transition shows its incoming side", st.Shown(["DP-2"]), "/one");
        Same("a restored wallpaper still loading", st.Shown(["DP-3"]), "/nine");
        Same("nothing on a screen", st.Shown(["DP-1"]), null);
        Same("the first of several that shows something", st.Shown(["DP-4", "DP-1", "DP-3"]), "/nine");
        Same("any screen", st.Shown(null), "/one");
        Same("All's rotation", st.Order("all"), new PlayerState.PlayOrder("/two", ["/zero"], ["/one"], ["/zero", "/two", "/one"]));
        Same("a screen's own rotation", st.Order("s2"), new PlayerState.PlayOrder("/one", [], [], ["/one"]));
        Same("a rotation with nothing on yet", st.Order("s3"), null);
        Same("a screen without one", st.Order("s1"), null);
        var none = new PlayerState(null);
        Same("no player", new object?[] { none.Connected(f), none.Shown(null), none.Order("all") }, new object?[] { null, null, null });
    }

    // the screen level: which screen's values a source takes, the chain (never a product), the sound rule, scenes on All
    private static void ScreenLevelAssertions(List<string> fails)
    {
        var left = new ScreenSetup { Id = "s1", Name = "Left", Connector = "VIRTUAL-1", Follow = true };
        var right = new ScreenSetup { Id = "s2", Name = "Right", Connector = "VIRTUAL-2", Follow = false, Volume = 40, FpsCap = 24, X = 100 };
        List<ScreenSetup> screens = [left, right];
        string[] both = ["VIRTUAL-1", "VIRTUAL-2"];
        if (ScreenRules.LevelOf(["VIRTUAL-2"], screens) != right) fails.Add("screen level: an own screen's source → its setup");
        if (ScreenRules.LevelOf(both, screens) != null) fails.Add("screen level: a source across screens → the globals");
        if (ScreenRules.LevelOf(["VIRTUAL-1"], screens) != null) fails.Add("screen level: a follower's source → the globals");
        double V(int v) => MpvPropertyMap.VolumeDb(v);
        bool Near(double a, double b) => Math.Abs(a - b) < 1e-9;
        if (!Near(LiascapePlayerMedia.GainUserOf(null, 30, null, 40, null, () => 80), V(30)))
            fails.Add("screen level: an item's own volume 30 on a screen at 40 → VolumeDb(30), not 30 × 40 %");
        if (!Near(LiascapePlayerMedia.GainUserOf(null, null, null, 40, null, () => 80), V(40))) fails.Add("screen level: no item value → the screen's 40");
        if (!Near(LiascapePlayerMedia.GainUserOf(null, null, null, null, null, () => 80), V(80))) fails.Add("screen level: a follower → the global 80");
        if (!Near(LiascapePlayerMedia.GainUserOf(null, null, V(20), 40, V(70), () => 80), V(20))) fails.Add("screen level: a screen drag beats its own value");
        if (!Near(LiascapePlayerMedia.GainUserOf(null, null, null, 40, V(70), () => 80), V(40))) fails.Add("screen level: a global drag leaves a screen's own value");
        if (!Near(LiascapePlayerMedia.SpeedOf(null, null, null, 1.5, null, () => 1.0), 1.5)) fails.Add("screen level: the screen's speed");
        var g = new AppSettings { Volume = 80, VideoFpsCap = 60 };
        var own = LiascapePlayerMedia.DesiredWith(g, new LiascapePlayerMedia.Lvl(right, 0));
        var fol = LiascapePlayerMedia.DesiredWith(g, new LiascapePlayerMedia.Lvl(null, -96));
        if (!Near((double)own["gain.user"], V(40)) || (double)own["fps_cap"] != 24) fails.Add($"screen level: Desired on Right = {own["gain.user"]} / fps {own["fps_cap"]}, want VolumeDb(40) / 24");
        if (own.ContainsKey("gain.screen")) fails.Add("screen level: a new source at gain.screen 0 carries it (its unity default)");
        if (!Near((double)fol["gain.user"], V(80)) || (double)fol["fps_cap"] != 60 || (double)fol["gain.screen"] != -96)
            fails.Add($"screen level: Desired on a follower = {fol["gain.user"]} / fps {fol["fps_cap"]} / screen {fol.GetValueOrDefault("gain.screen")}, want VolumeDb(80) / 60 / -96");
        if (ScreenRules.ScreenGainDb(new ScreenSetup { Muted = true }) != -96 || ScreenRules.ScreenGainDb(right) != 0 || ScreenRules.ScreenGainDb(null) != 0)
            fails.Add("screen level: only a muted screen of its own is at gain.screen -96");
        ScreenSoundAssertions(fails);
        // scenes on All: the screens by id, on whatever connector they are
        string[] ids = ["s1", "s2"];
        left.AllowScenes = false;
        if (ScreenRules.ScenesBlockedOnAll(screens, ids) != "Left doesn't allow scenes") fails.Add("scenes: a follower with scenes off blocks All's");
        if (ScreenRules.ScenesBlockedOnAll(screens, ["s2"]) != null) fails.Add("scenes: a follower not connected blocks nothing");
        var other = new ScreenSetup { Id = "s3", Name = "Other", Connector = "VIRTUAL-1", X = 50 };
        if (ScreenRules.ScenesBlockedOnAll([left, other, right], ["s3", "s2"]) != null)
            fails.Add("scenes: a screen not connected blocks All's scenes, another monitor being on the connector it was on");
        left.Use = false; other.Use = false;
        if (ScreenRules.ScenesBlockedOnAll([left, other], ["s1", "s3"]) != "Left doesn't allow scenes")
            fails.Add("scenes: with no screen in use connected, the first one shows the wallpaper and its rule holds");
        if (ScreenRules.ScenesBlockedOnAll([left, right], ids) != null) fails.Add("scenes: a screen out of use blocks nothing while another is in use");
        left.Use = true; left.Follow = false;
        if (ScreenRules.ScenesBlockedOnAll(screens, ids) != null) fails.Add("scenes: the same screen of its own leaves All's scenes");
        var f = new ScreensFile { Screens = screens };
        if (ScreenRules.SceneRefusal("s1", true, f, ids) != "Left doesn't allow scenes") fails.Add("scenes: a scene on a screen with scenes off is refused");
        if (ScreenRules.SceneRefusal("s1", false, f, ids) != null) fails.Add("scenes: a video on a screen with scenes off plays");
    }

    // a wallpaper set per screen (LibMeta.Screens): what each place plays it at, what a save keeps, the choice and its Undo
    private static void ItemPlaceAssertions(List<string> fails)
    {
        ScreensService.Update(f => f.Screens =
        [
            new ScreenSetup { Id = "s1", Connector = "VIRTUAL-1" },
            new ScreenSetup { Id = "s2", Connector = "VIRTUAL-2", X = 10, Follow = false, Volume = 40 },
        ]);
        string scene = Path.Combine(LibraryStore.SourceDir(LibraryStore.Imported), "place");
        Directory.CreateDirectory(scene);
        File.WriteAllText(Path.Combine(scene, "project.json"), """{"type":"scene","general":{"properties":{"n":{"type":"slider","min":0,"max":9,"value":1},"b":{"type":"bool","value":false}}}}""");
        LibraryStore.SetMeta(scene, m => { m.SceneLoudness = new() { ["base"] = new() { Estimate = new() { Lufs = -20, PeakDbfs = -6 } }, ["there"] = new() { Estimate = new() { Lufs = -30, PeakDbfs = -9 } } }; m.SceneLoudnessFp = "base"; });
        var g = new AppSettings { Volume = 80, NormalizeAudio = false };
        int volume = SettingsService.Load().Volume;
        SettingsService.Update(s => s.Volume = 80);
        var s2 = ScreensService.Load().Screens.First(s => s.Id == "s2");
        LiascapePlayerMedia.Lvl all = new(null, 0), right = new(s2, 0, "s2");
        LibMeta M() => LibraryStore.GetMeta(scene)!;
        double Db(string place) => Convert.ToDouble(LiascapePlayerMedia.SourceProps(scene, g, d => d, place == "all" ? all : right)["gain.user"]);
        void Vol(string what, int onAll, int onRight)
        {
            if (Math.Abs(Db("all") - MpvPropertyMap.VolumeDb(onAll)) > 1e-6 || Math.Abs(Db("s2") - MpvPropertyMap.VolumeDb(onRight)) > 1e-6)
                fails.Add($"per screen, {what}: {Db("all"):0.##} / {Db("s2"):0.##} dB, want {onAll} % / {onRight} %");
        }
        void Is(string what, object? got, object? want) { if (!Equals(got, want)) fails.Add($"per screen, {what}: {got ?? "null"}, want {want ?? "null"}"); }
        JsonElement J(object v) => JsonSerializer.SerializeToElement(v);
        string? Prop(string place, string name) => M().At(place).SceneProps?.GetValueOrDefault(name) is { ValueKind: not JsonValueKind.Undefined } v ? v.ToString() : null;

        Is("a place on one that isn't", LibraryService.PlaceRefusal(scene, "s2") != null, true);
        LibraryService.SaveVolumeOverride(scene, 50); LibraryService.SaveSceneProp(scene, "n", J(3));
        Vol("the same everywhere", 50, 50);
        LibraryService.SetPerScreen(scene, true, out _);
        Is("turned on", M().Screens?.Count, 0); Vol("turned on", 50, 50);
        Is("a known screen", LibraryService.PlaceRefusal(scene, "s2"), null); Is("an unknown one", LibraryService.PlaceRefusal(scene, "s9"), Liascape.Web.ScreenOps.NoSuchScreen);
        LibraryService.SaveVolumeOverride(scene, 30, "s2"); Vol("30 there", 50, 30);
        LibraryService.SaveVolumeOverride(scene, 80, "s2"); Vol("the global's value there is a value of its own over the wallpaper's 50", 50, 80);
        LibraryService.SaveVolumeOverride(scene, 50, "s2"); Is("the wallpaper's own value there is none", M().Screens!.Count, 0);
        LibraryService.SaveVolumeOverride(scene, 30, "s2"); LibraryService.SaveVolumeOverride(scene, null, "s2"); Vol("reset there", 50, 50);
        LibraryService.SaveVolumeOverride(scene, null); Vol("no value at all: the screen's 40", 80, 40);
        LibraryService.SaveVolumeOverride(scene, 40, "s2"); Is("the screen's own value there is none", M().Screens!.Count, 0);
        LibraryService.SaveVolumeOverride(scene, 50); LibraryService.SaveVolumeOverride(scene, 30, "s2"); LibraryService.SaveSpeedOverride(scene, 2, "all");
        LibraryService.StepVolumeOverride(scene, 5); Vol("a volume key: All's", 55, 30);
        // scene properties, with the loudness of the configuration they make
        LibraryService.SaveSceneProp(scene, "n", J(1), "s2");
        Is("n on All", Prop("all", "n"), "3"); Is("the scene's default there, over the wallpaper's 3", Prop("s2", "n"), "1");
        LibraryStore.SetMeta(scene, m => m.Screens!["s2"].SceneLoudnessFp = "there");
        Is("loudness on All", M().At("all").LoudnessI, M().LoudnessI); Is("loudness there", M().At("s2").LoudnessI, -30.0); Is("its own entry", M().SceneLoudnessFp, "base");
        LibraryService.SaveSceneProp(scene, "b", J(true), "s2"); Is("b there", Prop("s2", "b"), "True"); Is("b on All", Prop("all", "b"), null);
        LibraryService.SaveSceneProp(scene, "n", null, "s2"); Is("n reset there", Prop("s2", "n"), "3");
        // a screen the screens file has no more: its values go with the next save
        LibraryStore.SetMeta(scene, m => m.Screens!["gone"] = new() { Volume = 1 }); LibraryService.SaveVolumeOverride(scene, 31, "s2");
        Is("a forgotten screen's values", M().Screens!.ContainsKey("gone"), false);
        // the same everywhere again, and its Undo
        LibraryService.SetPerScreen(scene, false, out var was);
        Is("off", M().Screens, null); Vol("off: All's", 55, 55); Is("off: All's speed", M().Speed, 2.0); Is("off: values thrown away", was != null, true);
        LibraryService.RestorePerScreen(scene, was!); Vol("undone", 55, 31); Is("undone: b", Prop("s2", "b"), "True"); Is("undone: its own volume", M().Volume, 50);
        // no place: everywhere, that value alone
        LibraryService.SaveVolumeOverride(scene, 60); Vol("everywhere", 60, 60); Is("the speed on All stays", M().At("all").Speed, 2.0);
        LibraryService.SaveSceneProp(scene, null, null); Is("every property back", Prop("s2", "b") ?? Prop("all", "n"), null);
        LibraryService.SaveSpeedOverride(scene, null); LibraryService.SetPerScreen(scene, false, out was); Is("off with nothing to lose: no Undo", was, null);
        ScreensService.Update(f => f.Screens = []);
        SettingsService.Update(s => s.Volume = volume);
        LibraryStore.Remove(scene); Directory.Delete(scene, true);
    }

    // "Sound from": the saved list made whole, as the player takes it, and each wallpaper's level for "loudest". Who is
    // heard by it: the player's own tests (src/player/src/heard.rs).
    private static void ScreenSoundAssertions(List<string> fails)
    {
        ScreenSetup S(string id, int x, string connector) => new() { Id = id, Name = id, X = x, Connector = connector };
        List<ScreenSetup> screens = [S("s1", 0, "DP-1"), S("s2", 100, "DP-2")];
        void Order(string what, List<string>? saved, string want)
        {
            var got = string.Join(",", ScreenRules.SoundOrder(saved, ScreenIdentity.InOrder(screens)));
            if (got != want) fails.Add($"sound order, {what}: {got}, want {want}");
        }
        Order("no list yet: the first screen on top", null, "s1,s2,all,loudest");
        Order("as the user put it", ["loudest", "s2", "all", "s1"], "loudest,s2,all,s1");
        Order("unknown, repeated and missing entries", ["s2", "first", "s2", "gone"], "s2,s1,all,loudest");
        screens.Add(S("s3", -50, "DP-3"));
        Order("a new screen, left of the others: behind the last screen", ["s2", "all", "s1", "loudest"], "s2,all,s1,s3,loudest");
        Order("no screen in it yet", ["loudest", "all"], "s3,s1,s2,loudest,all");
        screens.RemoveAt(0);
        Order("a screen forgotten", ["s1", "s2", "s3", "all", "loudest"], "s2,s3,all,loudest");

        screens = [S("s1", 0, "DP-1"), S("s2", 100, "DP-2"), S("s3", -50, "DP-1")];
        var f = new ScreensFile { Screens = screens, SoundFrom = ["loudest", "s2", "s1", "all", "s3"] };
        void Sent(string what, Dictionary<string, string> connected, string want)
        {
            var (order, arranged) = ScreenRules.SoundFrom(f, connected);
            var got = string.Join(",", order) + " / " + string.Join(",", arranged);
            if (got != want) fails.Add($"sound list for the player, {what}: {got}, want {want}");
        }
        Sent("s3 on the connector s1 was on", new() { ["s3"] = "DP-1", ["s2"] = "DP-2" }, "loudest,DP-2,all,DP-1 / DP-1,DP-2");
        Sent("s2 unplugged: by the connector it was on", new() { ["s1"] = "DP-1" }, "loudest,DP-2,DP-1,all / DP-1,DP-2");

        // an old file's value is no list: the default, never a file that doesn't load
        var old = JsonSerializer.Deserialize<ScreensFile>("""{"Screens":[{"Id":"s1"}],"Sound":"all"}""")!;
        ScreensService.Normalize(old);
        if (string.Join(",", old.SoundFrom) != "s1,all,loudest") fails.Add($"sound: an old file's list is {string.Join(",", old.SoundFrom)}");

        var off = new AppSettings { NormalizeAudio = false, NormalizeTargetLufs = -14 };
        var norm = new AppSettings { NormalizeAudio = true, NormalizeTargetLufs = -14 };
        var measured = new LibMeta { LoudnessI = -30, LoudnessTP = -8, LoudnessLRA = 1, LoudnessThresh = -40 };
        void Level(string what, string? path, LibMeta? m, AppSettings s, double want)
        {
            double got = LiascapePlayerMedia.LoudnessLufs(path, m, s);
            if (Math.Abs(got - want) > 1e-6) fails.Add($"loudness_lufs, {what}: {got}, want {want}");
        }
        Level("not measured: its volume alone places it", "/w/a.mp4", new LibMeta(), off, -14);
        Level("no item", null, null, off, -14);
        Level("measured", "/w/a.mp4", measured, off, -30);
        Level("normalized up to its peak's headroom", "/w/a.mp4", measured, norm, -23);
        Level("a silent track", "/w/a.mp4", new LibMeta { LoudnessSkip = true }, norm, LiascapePlayerMedia.SilentLufs);
    }

    // each output's scene frame rate: its screen's own, a follower's too, else the global; the global on every part of one picture
    private static void ScreenSceneFpsAssertions(List<string> fails)
    {
        ScreenSetup S(string id, int x, int? fps, bool follow = true) => new()
        { Id = id, Connector = "C-" + id, X = x, Width = 640, Height = 360, LogicalWidth = 640, LogicalHeight = 360, SceneFps = fps, Follow = follow };
        var f = new ScreensFile { Screens = [S("a", 0, null), S("b", 640, 60), S("c", 1280, 0, follow: false)] };
        var on = f.Screens.ToDictionary(s => s.Id, s => s.Connector);
        void Is(string what, string want, string[]? laid = null, string[]? outputs = null)
        {
            var got = string.Join(" ", ScreenRules.SceneFps(f, outputs ?? on.Values.ToArray(), on, laid ?? [], 15).OrderBy(p => p.Key, StringComparer.Ordinal).Select(p => $"{p.Key[2..]}={p.Value}"));
            if (got != want) fails.Add($"scene frame rate, {what}: {got}, want {want}");
        }
        Is("the global, a follower's own, 0 on a screen of its own", "a=15 b=60 c=0");
        Is("an output no setup is on", "a=15 b=60 c=0 x=15", outputs: ["C-a", "C-b", "C-c", "C-x"]);
        f.Span = true;
        Is("one picture across a and b: both the global, c its own", "a=15 b=15 c=0");
        f.Screens[1].Follow = false;
        Is("b its own again, its switch still to start: the picture's part stays at the global", "a=15 b=15 c=0", laid: ["C-a", "C-b"]);
        Is("…its switch started", "a=15 b=60 c=0");
        f.Screens[1].Follow = true;
        on["b"] = "C-z"; on.Remove("a");
        Is("b on another connector, a unplugged: no picture to share", "c=0 z=60");
    }

    // one picture across the screens: which screens are in it, where each one's part lies, what its fit is
    private static void ScreenSpanAssertions(List<string> fails)
    {
        ScreenSetup S(string id, int x, int y, int w, int h, double scale = 1) => new()
        {
            Id = id, Name = id, Connector = "C-" + id, X = x, Y = y, Width = w, Height = h,
            LogicalWidth = (int)Math.Round(w / scale), LogicalHeight = (int)Math.Round(h / scale),
        };
        // "id=x,y,w,h/canvas" of each connected screen, "id" alone for the whole picture
        string Parts(ScreensFile f, params string[] off)
        {
            var on = f.Screens.Where(s => !off.Contains(s.Id)).ToDictionary(s => s.Id, s => s.Connector);
            var parts = ScreenSpan.Parts(f, on);
            return string.Join(" ", parts.OrderBy(p => p.Key, StringComparer.Ordinal).Select(p => p.Key[2..] + (p.Value is { } v ? $"={v[0]},{v[1]},{v[2]},{v[3]}/{v[4]}x{v[5]}" : "")));
        }
        void Is(string what, string got, string want) { if (got != want) fails.Add($"one picture, {what}: {got}, want {want}"); }
        ScreensFile File(params ScreenSetup[] s) => new() { Span = true, Screens = [.. s] };
        var two = File(S("a", 0, 0, 640, 360), S("b", 640, 0, 640, 360));
        Is("two side by side", Parts(two), "a=0,0,640,360/1280x360 b=640,0,640,360/1280x360");
        two.Span = false;
        Is("off", Parts(two), "a b");
        two.Span = true;
        Is("one of two unplugged", Parts(two, "b"), "a");
        two.Screens[1].Follow = false;
        Is("one of two with its own", Parts(two), "a b");
        two.Screens[1].Follow = true; two.Screens[1].Use = false;
        Is("one of two not in use", Parts(two), "a b");
        Is("the canvas starts at the top left screen", Parts(File(S("a", -640, 100, 640, 360), S("b", 0, 0, 320, 180))), "a=0,100,640,360/960x460 b=640,0,320,180/960x460");
        Is("one over the other", Parts(File(S("a", 0, 360, 640, 360), S("b", 0, 0, 640, 360))), "a=0,360,640,360/640x720 b=0,0,640,360/640x720");
        Is("a scaled screen counts as large as it is on the desktop", Parts(File(S("a", 0, 0, 3840, 2160, 2), S("b", 1920, 0, 1920, 1080))), "a=0,0,1920,1080/3840x1080 b=1920,0,1920,1080/3840x1080");
        var three = File(S("a", 0, 0, 640, 360), S("b", 640, 0, 640, 360), S("c", 1280, 0, 640, 360));
        three.Screens[1].Follow = false;
        Is("its own between two: its place stays empty", Parts(three), "a=0,0,640,360/1920x360 b c=1280,0,640,360/1920x360");
        three.Screens[1].Follow = true;
        Is("three", Parts(three), "a=0,0,640,360/1920x360 b=640,0,640,360/1920x360 c=1280,0,640,360/1920x360");
        Is("three, the last one unplugged", Parts(three, "c"), "a=0,0,640,360/1280x360 b=640,0,640,360/1280x360");
        var unknown = File(S("a", 0, 0, 3840, 2160, 2), S("b", 3840, 0, 1920, 1080));
        unknown.Screens[1].LogicalWidth = 0;
        Is("a logical size unknown: pixels for both", Parts(unknown), "a=0,0,3840,2160/5760x2160 b=3840,0,1920,1080/5760x2160");
        unknown.Screens[1].Width = 0;
        Is("no size at all: no part", Parts(unknown), "a b");
        // no positions told: as the arrangement's map draws them (lint/screen-snap.mjs has the same case)
        Is("both at 0,0", Parts(File(S("a", 0, 0, 640, 360), S("b", 0, 0, 320, 180))), "a=0,0,640,360/960x360 b=640,0,320,180/960x360");
        // the fit
        two.Screens[1].Use = true; two.Screens[0].Fit = "fit";
        var ids = two.Screens.ToDictionary(s => s.Id, s => s.Connector);
        string Fit(string c) => ScreenSpan.FitOf(c, two, ScreenSpan.Parts(two, ids), ids, "fill");
        Is("its fit unset: All's, not the screen's", Fit("C-a"), "fill");
        two.SpanFit = "stretch";
        Is("its own fit", Fit("C-a") + Fit("C-b"), "stretchstretch");
        two.Span = false;
        Is("off: the screen's fit, else the global", Fit("C-a") + Fit("C-b"), "fitfill");
        two.SpanFit = "crop";
        ScreensService.Normalize(two);
        if (two.SpanFit != null) fails.Add("one picture: an unknown fit in screens.json is kept");
    }

    private static void ScreenTargetAssertions(List<string> fails)
    {
        var mixed = new Dictionary<string, string> { ["VIRTUAL-1"] = "all", ["VIRTUAL-2"] = "s2" };
        var both = new Dictionary<string, string> { ["VIRTUAL-1"] = "all", ["VIRTUAL-2"] = "all" };
        if (LiascapePlayerScreens.TargetOf(["out:VIRTUAL-2"], mixed) != "s2") fails.Add("screens: an own screen's output → its id");
        if (LiascapePlayerScreens.TargetOf(["out:VIRTUAL-1", "out:VIRTUAL-2"], both) != "all") fails.Add("screens: two followers → all");
        if (LiascapePlayerScreens.TargetOf(["out:VIRTUAL-1", "out:VIRTUAL-2"], mixed) != "all") fails.Add("screens: across groups → all");
        if (LiascapePlayerScreens.TargetOf(["out:VIRTUAL-9"], mixed) != "all") fails.Add("screens: an output not seen yet → all");
        if (LiascapePlayerScreens.Alias("s2") != "outs:s2" || LiascapePlayerScreens.Alias("all") != "outs:all")
            fails.Add("screens: Alias(s2) == outs:s2, Alias(all) == outs:all");
        // one program per output set: All's on outs:all, a screen's on its own alias, events routed by their id
        var s2 = PlayerProgram.For("s2");
        if (PlayerProgram.All.Id != "prog:main" || PlayerProgram.All.Outputs != "outs:all" || PlayerProgram.For("all") != PlayerProgram.All)
            fails.Add("programs: All = prog:main on outs:all");
        if (s2.Id != "prog:s2" || s2.Outputs != "outs:s2" || s2.Target != "s2" || PlayerProgram.For("s2") != s2)
            fails.Add("programs: For(s2) = prog:s2 on outs:s2, one instance");
        var ev = JsonSerializer.SerializeToElement(new { id = "prog:s2" });
        var evMain = JsonSerializer.SerializeToElement(new { id = "prog:main" });
        if (PlayerProgram.OfEvent(ev) != s2 || PlayerProgram.OfEvent(evMain) != PlayerProgram.All
            || PlayerProgram.OfEvent(JsonSerializer.SerializeToElement(new { id = "src3" })) != null)
            fails.Add("programs: an event goes to the program its id names");
        if (LiascapePlayerProgram.KeyOf(null, "s2") != "bar:s2" || LiascapePlayerProgram.KeyOf(" X ", "s2") != "name:X" || LiascapePlayerProgram.KeyOf(null) != "bar")
            fails.Add("programs: KeyOf — a screen's own bar is bar:<id>, a saved name the same on every screen");
    }

    // ---- screens: which setup a seen monitor is, its serial and default name, a file's bounds ----------------------------
    private static void ScreenIdentityAssertions(List<string> fails)
    {
        ScreenSetup S(string id, string make, string model, string serial, string conn) =>
            new() { Id = id, Make = make, Model = model, Serial = serial, Connector = conn };
        SeenOutput Seen(string conn, string make, string model, string serial) => new(conn, make, model, serial, 0, 0, 1920, 1080, 1920, 1080);
        string? M(List<ScreenSetup> known, SeenOutput seen, ISet<string>? taken = null) =>
            ScreenIdentity.Match(known, seen, taken ?? new HashSet<string>())?.Id;

        var bySerial = new List<ScreenSetup> { S("s1", "Acme", "X1", "SN42", "DP-1") };
        if (M(bySerial, Seen("HDMI-A-1", "Acme", "X1", "SN42")) != "s1")
            fails.Add("screens: a serial is the same screen on another connector");
        var plain = new List<ScreenSetup> { S("s1", "Acme", "X1", "", "DP-1") };
        if (M(plain, Seen("DP-1", "Acme", "X1", "")) != "s1")
            fails.Add("screens: no serial — make + model + connector is that screen");
        if (M(plain, Seen("DP-2", "Acme", "X1", "")) != null)
            fails.Add("screens: no serial on another connector is a new screen");
        // two of one model without serials: each keeps its own connector's setup, none is taken twice
        var twins = new List<ScreenSetup> { S("A", "Acme", "X1", "", "DP-1"), S("B", "Acme", "X1", "", "DP-2") };
        var taken = new HashSet<string>();
        var first = M(twins, Seen("DP-2", "Acme", "X1", ""), taken);
        if (first != null) taken.Add(first);
        var second = M(twins, Seen("DP-1", "Acme", "X1", ""), taken);
        if (second != null) taken.Add(second);
        if (first != "B" || second != "A") fails.Add($"screens: two of one model matched {first}/{second}, want B/A");
        if (M(twins, Seen("DP-3", "Acme", "X1", ""), taken) != null) fails.Add("screens: a third of the model is a new screen");
        var again = new HashSet<string>();
        var d1 = M(twins, Seen("DP-2", "Acme", "X1", ""), again);
        if (d1 != null) again.Add(d1);
        if (M(twins, Seen("DP-2", "Acme", "X1", ""), again) != null) fails.Add("screens: one setup matched twice");
        if (M(plain, Seen("DP-1", "Acme", "X1", "SN42")) != "s1")
            fails.Add("screens: a serial reported for the first time keeps the connector's setup");
        if (M(bySerial, Seen("DP-1", "Acme", "X1", "SN43")) != null)
            fails.Add("screens: another serial on the same connector is another monitor");

        if (ScreenIdentity.SerialFrom("Acme X1 SN42 (DP-1)", "Acme", "X1", "DP-1") != "SN42") fails.Add("screens: SerialFrom");
        if (ScreenIdentity.SerialFrom("Acme X1 (DP-1)", "Acme", "X1", "DP-1") != "") fails.Add("screens: SerialFrom without one");
        if (ScreenIdentity.SerialFrom("", "Acme", "X1", "DP-1") != "") fails.Add("screens: SerialFrom of nothing");

        if (ScreenIdentity.DefaultName(Seen("DP-1", "Acme", "X1", ""), []) != "X1") fails.Add("screens: DefaultName is the model");
        if (ScreenIdentity.DefaultName(Seen("DP-1", "Acme", "X1", ""), ["X1"]) != "X1 2") fails.Add("screens: DefaultName taken");
        if (ScreenIdentity.DefaultName(Seen("DP-1", "Acme", "", ""), []) != "DP-1") fails.Add("screens: DefaultName without a model");

        var inOrder = ScreenIdentity.InOrder([new ScreenSetup { Id = "s2", X = 1920 }, new ScreenSetup { Id = "s1", X = 0 }]);
        if (string.Join(",", inOrder.Select(s => s.Id)) != "s1,s2") fails.Add("screens: InOrder by X");

        var f = new ScreensFile
        {
            Keybinds = "nearest", SoundFrom = ["first"],
            Screens = [new ScreenSetup { Id = "s1", Volume = 140, Fit = "stretch", Speed = 9, FpsCap = -1, SceneFps = 900 }],
        };
        ScreensService.Normalize(f);
        var n = f.Screens[0];
        if (f.Keybinds != "all" || string.Join(",", f.SoundFrom) != "s1,all,loudest" || n.Volume != 100 || n.Fit != null || n.Speed != 4 || n.FpsCap != 0 || n.SceneFps != 480)
            fails.Add($"screens: Normalize → {f.Keybinds}/{string.Join(",", f.SoundFrom)}/{n.Volume}/{n.Fit}/{n.Speed}/{n.FpsCap}/{n.SceneFps}");
        ScreensFileAssertions(fails);
    }

    // a screens.json that can't be read (truncated, or a bare `null`) is set aside whole by a change, never by an Update that
    // changes nothing; a missing one is created.
    // On a private file, never the user's.
    private static void ScreensFileAssertions(List<string> fails)
    {
        var dir = Directory.CreateTempSubdirectory("liascape-screens-");
        try
        {
            var path = Path.Combine(dir.FullName, "screens.json");
            foreach (var bad in new[] { "{\"Screens\": [{\"Id\": \"s1\"", "null" })
            {
                File.WriteAllText(path, bad);
                ScreensService.Update(path, f => f.Picked = "all");
                if (File.ReadAllText(path) != bad) fails.Add($"screens: an Update that changes nothing wrote over an unreadable file ({bad})");
                ScreensService.Update(path, f => f.Keybinds = "focused");
                var aside = Directory.GetFiles(dir.FullName, "screens.json.bad-*");
                if (aside.Length != 1 || File.ReadAllText(aside[0]) != bad) fails.Add($"screens: Update set {aside.Length} files aside over {bad}");
                foreach (var a in aside) File.Delete(a);
            }
            File.Delete(path);
            var saved = ScreensService.Update(path, f => f.NextId = 3);
            if (saved.NextId != 3 || !File.Exists(path)) fails.Add("screens: Update didn't create a missing file");
        }
        finally { dir.Delete(true); }
    }

    // ---- what a live ack may cover: only an unbroken run of handled seqs after the last ack ----------------------------
    private static void OutboxAckAssertions(List<string> fails)
    {
        void Check(string what, long done, long[] handled, long want, long[] left)
        {
            var set = new SortedSet<long>(handled);
            long got = LiascapePlayerClient.AdvanceAcked(set, done);
            if (got != want || !set.SetEquals(left))
                fails.Add($"outbox ack {what}: {got} left [{string.Join(",", set)}], want {want} left [{string.Join(",", left)}]");
        }
        Check("the next seq", 5, [6], 6, []);
        Check("a run, handled out of order", 5, [8, 6, 7], 8, []);
        Check("a gap holds (#7 not handled: its store is running or threw)", 5, [6, 8], 6, [8]);
        Check("nothing next", 5, [7], 5, [7]);
        Check("already covered by the drain", 5, [3, 5], 5, []);
    }

    // ---- a fact the library couldn't save stays in the outbox, and only that ---------------------------------------------
    // A stand-in player keeps the outbox and its acks (by the highest seq, as the real one); the library is private, one of
    // its indexes a link to /proc/self/mem (its read fails with EIO for anyone), then one in a folder nothing can be written to.
    private static void OutboxDrainAssertions(List<string> fails)
    {
        string tmp = Path.Combine("/tmp", $"lsp-outbox-{Environment.ProcessId}");
        string? was = Environment.GetEnvironmentVariable("XDG_DATA_HOME");
        var toldWas = PlayerHelper.OnSceneCrashed;
        string locked = "";
        Directory.CreateDirectory(tmp);
        try
        {
            Environment.SetEnvironmentVariable("XDG_DATA_HOME", tmp);
            if (!LibraryStore.Root.StartsWith(tmp, StringComparison.Ordinal))
            {
                fails.Add($"outbox drain: the library ({LibraryStore.Root}) is not under the private data dir: not run");
                return;
            }
            string Scene(string source, string key) { var d = Path.Combine(LibraryStore.SourceDir(source), key); Directory.CreateDirectory(d); return d; }
            string a = Scene(LibraryStore.Imported, "sa"), b = Scene(LibraryStore.Workshop, "900000301"), c = Scene(LibraryStore.Local, "900000302");
            string gone = Path.Combine(LibraryStore.SourceDir(LibraryStore.Imported), "gone"), index = Path.Combine(LibraryStore.SourceDir(LibraryStore.Imported), "index.json");
            File.CreateSymbolicLink(index, "/proc/self/mem");

            var told = new List<string>();
            PlayerHelper.OnSceneCrashed = p => { lock (told) told.Add(Path.GetFileName(p)); };
            var entries = new List<(long Seq, string Json)>();
            void Add(string kind, object fields, DateTimeOffset at)
            {
                long seq = entries.Count + 1;
                entries.Add((seq, JsonSerializer.Serialize(new { seq, t_wall = at.ToString("yyyy-MM-dd'T'HH:mm:ss.fff'123456Z'", System.Globalization.CultureInfo.InvariantCulture), kind, fields })));
            }
            Thread.Sleep(50);
            var before = DateTimeOffset.UtcNow; // the scenes were made before it, the Clear below comes after it
            object Loud(string path) => new { path, key = "", lufs = -20.0, peak_dbfs = -10.0, seconds = 61.0, complete = true };
            Add("scene.loudness", Loud(b), before);
            Add("source.broken", new { path = a, reason = "crashed" }, before);
            Add("source.broken", new { path = b, reason = "crashed" }, before);
            Add("source.broken", new { path = gone, reason = "crashed" }, before);
            Add("scene.loudness", Loud(a), before);
            Add("scene.vram_exceeded", new { path = b, used_mib = 2, limit_mib = 1 }, before);

            using var fake = new ScriptedPlayer(Path.Combine(tmp, "p.sock"));
            long Acked() => fake.Asked.Where(x => x.Cmd == "outbox.ack").Select(x => { using var d = JsonDocument.Parse(x.Args); return d.RootElement.GetProperty("seq").GetInt64(); }).DefaultIfEmpty(0).Max();
            string Page()
            {
                using var d = JsonDocument.Parse(fake.Asked.Last(x => x.Cmd == "outbox.read").Args);
                long from = Math.Max(Acked(), d.RootElement.GetProperty("after").GetInt64());
                var page = entries.Where(x => x.Seq > from).Take(d.RootElement.GetProperty("limit").GetInt32()).Select(x => x.Json);
                return $"{{\"events\":[{string.Join(",", page)}],\"last_seq\":{entries.Count},\"dropped_before\":null}}";
            }
            fake.Result = cmd => cmd switch
            {
                "hello" => "{\"pid\":1,\"capabilities\":[]}",
                "outbox.read" => Page(),
                _ => "{}",
            };
            var client = new LiascapePlayerClient(fake.Path) { AutoSpawn = false };
            LiascapePlayerClient.Shared = client;
            LiascapePlayerMedia.Hook();
            void Drain(string what, long acked, string toldNow, int pages = 1)
            {
                int reads = fake.Asked.Count(x => x.Cmd == "outbox.read");
                client.DrainOutbox(Stopwatch.StartNew());
                LiascapePlayerMedia.Drain().Wait(5000);
                if (fake.Asked.Count(x => x.Cmd == "outbox.read") != reads + pages) fails.Add($"outbox drain, {what}: read {fake.Asked.Count(x => x.Cmd == "outbox.read") - reads} times, want {pages}");
                if (Acked() != acked) fails.Add($"outbox drain, {what}: acked #{Acked()}, want #{acked}");
                lock (told) if (string.Join(",", told) != toldNow) fails.Add($"outbox drain, {what}: the pages were told of [{string.Join(",", told)}], want [{toldNow}]");
            }

            Drain("an index that can't be read", 1, "900000301");
            if (LibraryService.HasCrashed(a)) fails.Add("outbox drain: a mark that can't be saved reads as saved — proved nothing");
            if (!LibraryService.HasCrashed(b)) fails.Add("outbox drain: a break after the one not saved is held back");
            if (LibraryStore.GetMeta(b)?.LoudnessI != -20) fails.Add($"outbox drain: the loudness before it: {LibraryStore.GetMeta(b)?.LoudnessI}, want −20");
            // a live fact stored since is not acked over it
            Add("scene.vram_exceeded", new { path = b, used_mib = 2, limit_mib = 1 }, DateTimeOffset.UtcNow);
            client.OutboxHandled(JsonSerializer.SerializeToElement(new { outbox_seq = 7 }));
            Thread.Sleep(300); // its ack would go out on another thread
            if (Acked() != 1) fails.Add($"outbox drain: a live fact's ack covered the entry not saved (#{Acked()})");

            LibraryService.ClearCrashed(b); // the user's Clear, while the break it lifts is still in the outbox
            Drain("read again, the index as it was", 1, "900000301");
            if (LibraryService.HasCrashed(b)) fails.Add("outbox drain: a break from before the user's Clear marked the scene again");

            File.Delete(index);
            Drain("the index can be written again", 7, "900000301,sa");
            if (!LibraryService.HasCrashed(a) || LibraryStore.GetMeta(a)?.LoudnessI != -20)
                fails.Add($"outbox drain: once the index works: crashed {LibraryService.HasCrashed(a)}, loudness {LibraryStore.GetMeta(a)?.LoudnessI}, want both saved");
            if (LibraryService.HasCrashed(b)) fails.Add("outbox drain: the cleared scene is marked by its old break");

            Add("source.broken", new { path = b, reason = "crashed" }, DateTimeOffset.UtcNow.AddMinutes(1));
            Drain("a new break after the Clear", 8, "900000301,sa,900000301");
            if (!LibraryService.HasCrashed(b)) fails.Add("outbox drain: a break after the user's Clear isn't marked");

            // the index can be read, but not written: the mark holds for this run; a loudness the index has already needs no write
            LibraryService.StoreSceneLoudness(c, "", -20, -10, 61, true);
            Add("scene.loudness", Loud(c), DateTimeOffset.UtcNow);
            Add("source.broken", new { path = c, reason = "crashed" }, DateTimeOffset.UtcNow);
            if (Environment.IsPrivilegedProcess) { fails.Add("outbox drain: run as root, whom a read-only folder doesn't stop: the failed write proved nothing"); return; }
            locked = LibraryStore.SourceDir(LibraryStore.Local);
            File.SetUnixFileMode(locked, UnixFileMode.UserRead | UnixFileMode.UserExecute);
            Drain("an index that can't be written", 9, "900000301,sa,900000301,900000302");
            if (!LibraryService.HasCrashed(c)) fails.Add("outbox drain: a mark whose write failed doesn't hold for the run");
            File.SetUnixFileMode(locked, UnixFileMode.UserRead | UnixFileMode.UserWrite | UnixFileMode.UserExecute);
            Drain("…and can again", 10, "900000301,sa,900000301,900000302");
            if (LibraryStore.GetMeta(c)?.Crashed != true) fails.Add("outbox drain: a mark whose write failed never reached the index");

            void NoneTold() { lock (told) told.Clear(); }
            void Unreadable() { File.Move(index, index + ".was"); File.CreateSymbolicLink(index, "/proc/self/mem"); }
            void Readable() { File.Delete(index); File.Move(index + ".was", index); }
            // a break while the backend listens: in the outbox, and told to it live
            void Live(string path)
            {
                Add("source.broken", new { path, reason = "crashed" }, DateTimeOffset.UtcNow);
                int n; lock (told) n = told.Count;
                LiascapePlayerMedia.OnEvent("source.broken", JsonSerializer.SerializeToElement(new { path, reason = "crashed", record = "", outbox_seq = entries.Count }));
                for (int i = 0; i < 100; i++) { lock (told) if (told.Count > n) break; Thread.Sleep(20); }
                Thread.Sleep(300); // an ack would go out on another thread
            }

            // a live break whose mark can't be saved: marked and told for this run, its entry kept until the index has it
            string live = Scene(LibraryStore.Imported, "live"), lifted = Scene(LibraryStore.Imported, "lifted");
            Thread.Sleep(50);
            NoneTold(); Unreadable();
            long held = Acked();
            Live(live);
            lock (told) if (string.Join(",", told) != "live") fails.Add($"outbox live: a break that can't be saved: the pages were told of [{string.Join(",", told)}], want [live]");
            if (!PlayerHelper.IsSkippedPath(live, scenesPlayable: true)) fails.Add("outbox live: a rotation still picks a scene whose mark couldn't be saved");
            if (Acked() != held) fails.Add($"outbox live: a break that can't be saved was acked (#{Acked()})");
            Drain("a live break held for the run, the index still unreadable", held, "live");
            // …and one whose Clear can't be saved either: its break stays lifted
            Live(lifted);
            if (!LibraryService.ClearCrashed(lifted)) fails.Add("outbox live: a mark held for the run couldn't be cleared");
            Readable();
            Drain("the live breaks once the index works", entries.Count, "live,lifted");
            if (LibraryStore.GetMeta(live)?.Crashed != true) fails.Add("outbox live: the held mark never reached the index");
            if (LibraryService.HasCrashed(lifted)) fails.Add("outbox live: a break from before a Clear held in memory marked the scene again");

            // a kept entry's Clear, while an earlier entry is held
            string kept = Scene(LibraryStore.Moewalls, "keptclear");
            File.WriteAllText(Path.Combine(LibraryStore.SourceDir(LibraryStore.Moewalls), "index.json"), "{\"keptclear\": {\"isScene\": true, \"addedAt\": \"x\"}}\n");
            LibraryService.ClearCrashed(a);
            Thread.Sleep(50); // the breaks below come after it
            NoneTold(); Unreadable();
            held = Acked();
            Add("source.broken", new { path = a, reason = "crashed" }, DateTimeOffset.UtcNow);
            Add("source.broken", new { path = kept, reason = "crashed" }, DateTimeOffset.UtcNow);
            Drain("a kept entry behind a held one", held, "keptclear");
            LibraryService.ClearCrashed(kept);
            Drain("a kept entry cleared meanwhile", held, "keptclear");
            if (LibraryService.HasCrashed(kept)) fails.Add("outbox drain: the Clear of a kept entry was undone by its old break");

            // several pages past the held entry
            for (int i = 0; i < 600; i++) Add("selftest.nothing", new { path = "" }, DateTimeOffset.UtcNow);
            string far = Scene(LibraryStore.Workshop, "900000303");
            Thread.Sleep(50);
            Add("source.broken", new { path = far, reason = "crashed" }, DateTimeOffset.UtcNow);
            Drain("two pages past a held entry", held, "keptclear,900000303", pages: 2);
            Readable();
            Drain("two pages, nothing held", entries.Count, "keptclear,900000303,sa", pages: 2);

            // a break older than the item: another copy has its name now. Times: the folder's or link's own birth
            string again = Scene(LibraryStore.Workshop, "900000304"), link = Path.Combine(LibraryStore.SourceDir(LibraryStore.Local), "900000305"),
                sameLink = Path.Combine(LibraryStore.SourceDir(LibraryStore.Local), "900000306"), ownCopy = Scene(LibraryStore.Local, "900000307");
            string steam = Directory.CreateDirectory(Path.Combine(tmp, "steam", "5")).FullName, steam6 = Path.Combine(tmp, "steam", "6");
            Directory.CreateSymbolicLink(sameLink, steam6);
            LibraryStore.SetMeta(again, m => m.Title = "first");
            if (Liascape.Web.LibraryFactsOps.BornMs(again) == null) fails.Add("outbox drain: no birth times on /tmp's filesystem: an older break proved nothing");
            Thread.Sleep(50);
            var old = DateTimeOffset.UtcNow;
            Thread.Sleep(50);
            Directory.Delete(again); LibraryStore.Remove(again);
            Scene(LibraryStore.Workshop, "900000304");
            Directory.SetLastWriteTimeUtc(again, old.UtcDateTime.AddDays(-1)); // a copy keeps its source's write time
            Directory.CreateSymbolicLink(link, steam);
            Directory.CreateDirectory(steam6); // Steam's update of the same item: the link stays
            Directory.Delete(ownCopy); Scene(LibraryStore.Local, "900000307");
            LibraryStore.SetMeta(ownCopy, m => m.AddedAt = old.ToUnixTimeSeconds() - 60); // the same item, its files made again (KeepOwnCopy)
            NoneTold();
            foreach (var p in new[] { again, link, sameLink, ownCopy }) Add("source.broken", new { path = p, reason = "crashed" }, old);
            Drain("breaks older than their items", entries.Count, "900000306,900000307");
            if (LibraryService.HasCrashed(again)) fails.Add("outbox drain: an old break marked a copy downloaded again since");
            if (LibraryService.HasCrashed(link)) fails.Add("outbox drain: an old break marked an item linked again since");

            // the library away: the empty folder its drive mounts on, then a link to nowhere
            string root = LibraryStore.Root, off = root + ".off", away = Scene(LibraryStore.Workshop, "900000308");
            Thread.Sleep(50);
            NoneTold();
            held = Acked();
            Add("source.broken", new { path = away, reason = "crashed" }, DateTimeOffset.UtcNow);
            Directory.Move(root, off);
            Directory.CreateDirectory(root);
            Drain("the library's drive not mounted", held, "");
            if (!LibraryService.StoreSceneLoudness(away, "", -20, -10, 61, true).Lost) fails.Add("outbox drain: a loudness counts as saved with the library's drive not mounted");
            if (Directory.EnumerateFileSystemEntries(root).Any()) fails.Add("outbox drain: files were made where the library's drive mounts");
            Directory.Delete(root, true);
            Directory.CreateSymbolicLink(root, Path.Combine(tmp, "nowhere"));
            Drain("the library a link to nowhere", held, "");
            if (!LibraryService.StoreSceneLoudness(away, "", -20, -10, 61, true).Lost) fails.Add("outbox drain: a loudness counts as saved with the library a link to nowhere");
            File.Delete(root);
            Directory.Move(off, root);
            Drain("the library back", entries.Count, "900000308");
            // …and an item that is really gone, in a source that never had an index: its entry goes
            Add("source.broken", new { path = Path.Combine(LibraryStore.SourceDir(LibraryStore.Desktophut), "gone"), reason = "crashed" }, DateTimeOffset.UtcNow);
            Drain("an item really gone", entries.Count, "900000308");
        }
        finally
        {
            if (locked.Length > 0) try { File.SetUnixFileMode(locked, UnixFileMode.UserRead | UnixFileMode.UserWrite | UnixFileMode.UserExecute); } catch { }
            LiascapePlayerMedia.Drain().Wait(5000);
            LiascapePlayerClient.Shared.StopEvents();
            LiascapePlayerClient.ResetShared();
            PlayerHelper.OnSceneCrashed = toldWas;
            Environment.SetEnvironmentVariable("XDG_DATA_HOME", was);
            try { Directory.Delete(tmp, true); } catch { }
        }
    }

    // ---- a rotation session → the player's program spec (LiascapePlayerProgram.BuildSpec) -----------------------------
    private static void ProgramSpecAssertions(List<string> fails)
    {
        var dir = Path.Combine(Path.GetTempPath(), $"lia-selftest-prog-{Environment.ProcessId}"); // never created: no file is read
        {
            string a = Path.Combine(dir, "a.mp4"), b = Path.Combine(dir, "b.mp4"), img = Path.Combine(dir, "c.png");
            var g = new AppSettings
            {
                AllowScenes = false, Volume = 50, Speed = 1.5, NoAudio = false, TransitionMethod = "frozen",
                GlobalIntervalSeconds = 30, GlobalSwitchWhenVideoEnds = true, GlobalMaxPlaySeconds = 600,
                GlobalSeparateSceneTiming = true, GlobalSwitchScenesAfterSeconds = 90,
                GlobalTransitionEnabled = true, GlobalTransitionEffectIds = ["fade", "wipe"], GlobalTransitionDurationMs = 400,
                GlobalTransitionDurationMaxMs = 900, GlobalTransitionShuffle = false, GlobalPlaylistStart = "resume",
            };
            var own = new PlaylistSettings
            {
                OverrideGlobalSettings = true, IntervalSeconds = 5, SwitchWhenVideoEnds = false, MaxPlaySeconds = 7,
                SeparateSceneTiming = false, SwitchScenesAfterSeconds = 12, TransitionEnabled = false, TransitionDurationMs = 0,
                PlaylistStart = "start_over",
            };
            var follows = new PlaylistSettings { OverrideGlobalSettings = false, MaxPlaySeconds = 7, PlaylistStart = "start_over" };
            string J(object? v) => JsonSerializer.Serialize(v);
            void Want(string what, object? got, object? want) { if (J(got) != J(want)) fails.Add($"program spec {what} = {J(got)}, want {J(want)}"); }

            // on_end (advance) vs timer: the interval → interval_ms; max / scene timing from EffectiveRotation
            var sp = LiascapePlayerProgram.BuildSpec([a, b, img], g, follows, shuffle: true, intervalSeconds: 30, advance: true, key: "name:Mix");
            Want("mode (advance)", sp.Mode, "on_end"); Want("interval_ms", sp.IntervalMs, 30_000L); Want("order", sp.Order, "shuffle");
            Want("max_ms (follows)", sp.MaxMs, 600_000L); Want("separate_scenes", sp.SeparateScenes, true); Want("scenes_after_ms", sp.ScenesAfterMs, 90_000L);
            Want("key", sp.Key, "name:Mix"); Want("start_mode (follows the global)", sp.StartMode, "resume"); Want("while_parked", sp.WhileParked, "rotate");
            Want("transition (globals)", sp.Transition, new Dictionary<string, object?> { ["enabled"] = true, ["effects"] = new[] { "fade", "wipe" },
                ["shuffle"] = false, ["duration_ms"] = 400.0, ["duration_max_ms"] = 900.0, ["method"] = "frozen" });
            var so = LiascapePlayerProgram.BuildSpec([a, b], g, own, shuffle: false, intervalSeconds: 5, advance: false, key: "bar");
            Want("mode (timer)", so.Mode, "timer"); Want("interval_ms (timer)", so.IntervalMs, 5_000L); Want("order", so.Order, "sequential");
            Want("max_ms (override)", so.MaxMs, 7_000L); Want("separate_scenes (override)", so.SeparateScenes, false); Want("scenes_after_ms (override)", so.ScenesAfterMs, 12_000L);
            Want("start_mode (override)", so.StartMode, "start_over");
            Want("transition (override: off, 0 ms)", (so.Transition["enabled"], so.Transition["duration_ms"]), (false, 0.0));
            g.TransitionMethod = "nonsense";
            Want("method (unknown → reveal)", LiascapePlayerProgram.TransitionMap(g, null)["method"], "reveal");
            // a damaged effect list in a file: the names that are there play, nothing throws
            foreach (var (list, want) in new[] { ("null", ""), ("[null,\"fade\",\"\"]", "fade") })
            {
                var gd = JsonSerializer.Deserialize<AppSettings>($"{{\"GlobalTransitionEffectIds\":{list}}}")!;
                var pd = JsonSerializer.Deserialize<PlaylistSettings>($"{{\"OverrideGlobalSettings\":true,\"TransitionEffectIds\":{list}}}")!;
                string Ids(Dictionary<string, object?> t) => string.Join(",", ((IEnumerable<string?>)t["effects"]!).Select(e => e ?? "null"));
                Want($"effects of a settings file with {list}", Ids(LiascapePlayerProgram.TransitionMap(gd, null)), want);
                Want($"effects of a playlist file with {list}", Ids(LiascapePlayerProgram.TransitionMap(gd, pd)), want);
                try { Want($"a copy of a playlist's settings with {list}", string.Join(",", pd.Clone().TransitionEffectIds), want); }
                catch (Exception e) { fails.Add($"program spec: a playlist file with {list} can't be copied: {e.GetType().Name}"); }
            }
            Want("key of a saved playlist / the bar", (LiascapePlayerProgram.KeyOf("Chill"), LiascapePlayerProgram.KeyOf(null), LiascapePlayerProgram.KeyOf(" ")), ("name:Chill", "bar", "bar"));
            Want("key of a playlist typed as a/b, as the bar and the list know it", (LiascapePlayerProgram.KeyOf(" a/b"), LiascapePlayerProgram.KeyOf("ab")), ("name:ab", "name:ab"));
            Want("start mode normalized", (AppSettings.PlaylistStartMode("RESUME"), AppSettings.PlaylistStartMode("whatever"), new PlaylistSettings().PlaylistStart, new AppSettings().GlobalPlaylistStart),
                ("resume", "start_over", "start_over", "start_over"));
            Want("cover mode normalized", (AppSettings.CoverMode("OFF"), AppSettings.CoverMode(" Fullscreen "), AppSettings.CoverMode("bogus"), AppSettings.CoverMode(null), new AppSettings().PauseWhenCovered),
                ("off", "fullscreen", "maximized", "maximized", "maximized"));
            g.RotateWhileParked = false;
            Want("while_parked (RotateWhileParked off)", LiascapePlayerProgram.BuildSpec([a, b], g, follows, shuffle: false, intervalSeconds: 30, advance: true, key: "bar").WhileParked, "hold");
            g.RotateWhileParked = true;

            // defaults = DesiredGlobal: the globals' values, kind video, Loop; no af (loudnorm is per item)
            var d = sp.Defaults;
            Want("defaults.gain.user", Math.Round((double)d["gain.user"]!, 2), -18.06); Want("defaults.speed", d["speed"], 1.5);
            Want("defaults.kind/loop/af", (d["kind"], d["loop"], d["af"]), ("video", true, ""));
            if (!d.ContainsKey("gain.mute") || !d.ContainsKey("hwdec") || !d.ContainsKey("no_audio")) fails.Add($"program defaults lack gain.mute/hwdec/no_audio: {J(d)}");
            // a plain video (nothing of its own) carries nothing; an image its kind; nothing is skipped (no scenes)
            Want("item a (a plain video)", sp.Items[0].Props, new Dictionary<string, object?>());
            Want("item c (an image)", sp.Items[2].Props, new Dictionary<string, object?> { ["kind"] = "image" });
            Want("skips (no scenes)", sp.Items.Select(i => i.Skip), new[] { false, false, false });
            // the rule over fake items: an item's own volume → only gain.user; a scene its kind/preview/normalize/props; the skip flag
            Dictionary<string, object?> Item(string path) => path switch
            {
                "v" => new(d) { ["path"] = "v", ["gain.user"] = -6.0 },
                "s" => new(d) { ["path"] = "s", ["kind"] = "scene", ["preview"] = "/p.jpg", ["gain.normalize"] = 3.5, ["scene_props"] = new Dictionary<string, object?> { ["x"] = 1 } },
                _ => new(d) { ["path"] = path },
            };
            var items = LiascapePlayerProgram.BuildItems(["v", "s", "z", "v"], d, Item, p => p == "s");
            Want("items (deduplicated)", items.Select(i => i.Path), new[] { "v", "s", "z" });
            Want("an item with its own volume", items[0].Props, new Dictionary<string, object?> { ["gain.user"] = -6.0 });
            Want("a scene item", items[1].Props.Keys.Order(), new[] { "gain.normalize", "kind", "preview", "scene_props" });
            Want("a crashed scene's skip", (items[1].Skip, items[0].Skip), (true, false));
            Want("an item like the defaults", items[2].Props, new Dictionary<string, object?>());
        }
    }

    // ---- a settings or bar save → what a running program is sent (PlayerProgram.ChangeOf) ----------------------------
    private static void ProgramChangeAssertions(List<string> fails)
    {
        AppSettings G(Action<AppSettings>? edit = null)
        {
            var s = new AppSettings
            {
                GlobalIntervalSeconds = 60, GlobalSwitchWhenVideoEnds = true, GlobalMaxPlaySeconds = 600, GlobalSeparateSceneTiming = true,
                GlobalSwitchScenesAfterSeconds = 90, GlobalTransitionEnabled = true, GlobalTransitionEffectIds = ["fade", "wipeLeft"],
                GlobalTransitionDurationMs = 400, GlobalPlaylistStart = "start_over", TransitionMethod = "reveal", RotateWhileParked = true,
            };
            edit?.Invoke(s);
            return s;
        }
        PlaylistSettings Own(Action<PlaylistSettings>? edit = null)
        {
            var p = new PlaylistSettings
            {
                OverrideGlobalSettings = true, IntervalSeconds = 5, SwitchWhenVideoEnds = false, MaxPlaySeconds = 0, SeparateSceneTiming = false,
                SwitchScenesAfterSeconds = 12, TransitionEnabled = false, TransitionEffectIds = ["circle"], PlaylistStart = "resume",
            };
            edit?.Invoke(p);
            return p;
        }
        var follows = Own(p => p.OverrideGlobalSettings = false); // its own values are there, unused
        void Want(string what, PlayerProgram.Change got, string want)
        {
            var has = string.Join(" ", new[] { (got.Limits, "limits"), (got.Rotation, "rotation"), (got.Transition, "transition"), (got.Start, "start"),
                (got.Parked, "parked") }.Where(x => x.Item1).Select(x => x.Item2));
            if (has != want || got.Any != (want != "")) fails.Add($"program change, {what}: [{has}], want [{want}]");
        }
        // one global at a time: a bar on the globals (or none saved) takes it, one with its own only what has no per-playlist value
        foreach (var (what, edit, want, wantOwn) in new (string, Action<AppSettings>, string, string)[]
        {
            ("nothing", s => s.GlobalTransitionEffectIds = ["fade", "wipeLeft"], "", ""),
            ("another setting", s => s.Volume = 7, "", ""),
            ("the interval", s => s.GlobalIntervalSeconds = 61, "rotation", ""),
            ("an interval over the maximum", s => s.GlobalIntervalSeconds = 700, "limits rotation", ""),
            ("switch at end", s => s.GlobalSwitchWhenVideoEnds = false, "rotation", ""),
            ("the maximum", s => s.GlobalMaxPlaySeconds = 700, "limits", ""),
            ("separate scene timing", s => s.GlobalSeparateSceneTiming = false, "limits", ""),
            ("switch scenes after", s => s.GlobalSwitchScenesAfterSeconds = 91, "limits", ""),
            ("the start mode", s => s.GlobalPlaylistStart = "resume", "start", ""),
            ("transitions off", s => s.GlobalTransitionEnabled = false, "transition", ""),
            ("the effects", s => s.GlobalTransitionEffectIds = ["fade"], "transition", ""),
            ("the transition's length", s => s.GlobalTransitionDurationMs = 500, "transition", ""),
            ("the transition's method", s => s.TransitionMethod = "frozen", "transition", "transition"),
            ("while parked", s => s.RotateWhileParked = false, "parked", "parked"),
        })
        {
            Want($"{what} × a bar on the globals", PlayerProgram.ChangeOf(G(), follows, G(edit), follows), want);
            Want($"{what} × no bar", PlayerProgram.ChangeOf(G(), null, G(edit), null), want);
            Want($"{what} × a bar of its own", PlayerProgram.ChangeOf(G(), Own(), G(edit), Own()), wantOwn);
        }
        // a bar's save, the globals as they are
        Want("a bar's own interval", PlayerProgram.ChangeOf(G(), Own(), G(), Own(p => p.IntervalSeconds = 6)), "rotation");
        Want("an unused interval", PlayerProgram.ChangeOf(G(), follows, G(), Own(p => { p.OverrideGlobalSettings = false; p.IntervalSeconds = 6; })), "");
        Want("the override on", PlayerProgram.ChangeOf(G(), follows, G(), Own()), "limits rotation transition start");
        Want("the override off", PlayerProgram.ChangeOf(G(), Own(), G(), follows), "limits rotation transition start");
    }

    // ---- the rotation: advance-on-end's minimum (= the interval field) / maximum (player-adapter.md § Rotation) ---------
    private static void PlayLimitAssertions(List<string> fails)
    {
        // effective: the playlist's own rotation only when it overrides the global one
        var g = new AppSettings { GlobalIntervalSeconds = 30, GlobalSwitchWhenVideoEnds = true, GlobalMaxPlaySeconds = 600,
                                  GlobalSeparateSceneTiming = true, GlobalSwitchScenesAfterSeconds = 90 };
        var own = new PlaylistSettings { OverrideGlobalSettings = true, IntervalSeconds = 5, SwitchWhenVideoEnds = false, MaxPlaySeconds = 0,
                                         SeparateSceneTiming = false, SwitchScenesAfterSeconds = 12 };
        var follows = new PlaylistSettings { OverrideGlobalSettings = false, IntervalSeconds = 5, SwitchWhenVideoEnds = false, MaxPlaySeconds = 7,
                                             SeparateSceneTiming = false, SwitchScenesAfterSeconds = 12 };
        void Eff(PlaylistSettings? p, (int, bool, int, bool, int) want, string what)
        {
            var got = PlayerHelper.EffectiveRotation(g, p);
            if (got != want) fails.Add($"EffectiveRotation({what}) = {got}, want {want}");
        }
        Eff(own, (5, false, 0, false, 12), "override"); Eff(follows, (30, true, 600, true, 90), "follows the globals");
        Eff(null, (30, true, 600, true, 90), "no playlist state");
        // the defaults ("0 = off unless set"): a video plays to its end however long — no minimum, no
        // maximum —, a scene / still image (they never end) switches after its own 30 min; globally and per playlist
        var d = new AppSettings(); var dp = new PlaylistSettings();
        var dG = (d.GlobalIntervalSeconds, d.GlobalSwitchWhenVideoEnds, d.GlobalMaxPlaySeconds, d.GlobalSeparateSceneTiming, d.GlobalSwitchScenesAfterSeconds);
        var dP = (dp.IntervalSeconds, dp.SwitchWhenVideoEnds, dp.MaxPlaySeconds, dp.SeparateSceneTiming, dp.SwitchScenesAfterSeconds);
        if (dG != (0, true, 0, true, 1800)) fails.Add($"default global rotation = {dG}, want (0, True, 0, True, 1800)");
        if (dP != (0, true, 0, true, 1800)) fails.Add($"default playlist rotation = {dP}, want (0, True, 0, True, 1800)");
        // a file written before the scene toggle loads with its defaults; an explicit value loads as written
        var pre = JsonSerializer.Deserialize<AppSettings>("""{"GlobalIntervalSeconds":0,"GlobalSwitchWhenVideoEnds":true,"GlobalMaxPlaySeconds":0}""")!;
        if ((pre.GlobalSeparateSceneTiming, pre.GlobalSwitchScenesAfterSeconds) != (true, 1800))
            fails.Add($"a settings.json without the scene keys loads them as {(pre.GlobalSeparateSceneTiming, pre.GlobalSwitchScenesAfterSeconds)}, want (True, 1800)");
        var exp = JsonSerializer.Deserialize<PlaylistSettings>("""{"SeparateSceneTiming":false,"SwitchScenesAfterSeconds":45}""")!;
        if ((exp.SeparateSceneTiming, exp.SwitchScenesAfterSeconds) != (false, 45))
            fails.Add($"a playlist's own scene timing loads as {(exp.SeparateSceneTiming, exp.SwitchScenesAfterSeconds)}, want (False, 45)");
        // the removed wait toggle / separate minimum: gone from the models (an old file's keys load as unknown ones)
        foreach (var t in new[] { typeof(AppSettings), typeof(PlaylistSettings), typeof(LastSession) })
            foreach (var name in new[] { "GlobalWaitForVideoEnd", "PlaylistWaitForVideoEnd", "WaitForVideoEnd", "GlobalMinPlaySeconds", "MinPlaySeconds" })
                if (t.GetProperty(name) != null) fails.Add($"{t.Name}.{name} still exists (the rotation redesign removed it)");
        var old = JsonSerializer.Deserialize<AppSettings>("""{"GlobalIntervalSeconds":20,"GlobalSwitchWhenVideoEnds":true,"GlobalWaitForVideoEnd":true,"GlobalMinPlaySeconds":9,"GlobalMaxPlaySeconds":0}""")!;
        if ((old.GlobalIntervalSeconds, old.GlobalSwitchWhenVideoEnds, old.GlobalMaxPlaySeconds) != (20, true, 0))
            fails.Add($"an old-model settings.json loads as {(old.GlobalIntervalSeconds, old.GlobalSwitchWhenVideoEnds, old.GlobalMaxPlaySeconds)}, want (20, True, 0) — its removed keys ignored");
        // the maximum is clamped 0…359999 (negative = off); "switch scenes after" 1…359999 (never 0)
        foreach (var (v, want, wantAfter) in new[] { (-5, 0, 1), (0, 0, 1), (1, 1, 1), (90, 90, 90), (359999, 359999, 359999), (400000, 359999, 359999) })
        {
            var s = new AppSettings { GlobalMaxPlaySeconds = v }; var p = new PlaylistSettings { MaxPlaySeconds = v };
            if (s.GlobalMaxPlaySeconds != want || p.MaxPlaySeconds != want) fails.Add($"max play time {v} → {s.GlobalMaxPlaySeconds}/{p.MaxPlaySeconds}, want {want}");
            var s2 = new AppSettings { GlobalSwitchScenesAfterSeconds = v }; var p2 = new PlaylistSettings { SwitchScenesAfterSeconds = v };
            if (s2.GlobalSwitchScenesAfterSeconds != wantAfter || p2.SwitchScenesAfterSeconds != wantAfter)
                fails.Add($"switch scenes after {v} → {s2.GlobalSwitchScenesAfterSeconds}/{p2.SwitchScenesAfterSeconds}, want {wantAfter}");
        }
        // the maximum is 0 (off) or at least the minimum under advance-on-end (it follows the minimum up); with
        // advance-on-end off the interval is a timer and the maximum is left alone
        foreach (var (adv, min, max, want) in new[] { (true, 60, 30, 60), (true, 60, 0, 0), (true, 60, 90, 90), (true, 60, 60, 60),
                                                      (true, 0, 5, 5), (false, 600, 40, 40), (true, 400000, 5, 359999) })
            if (AppSettings.RotationMax(adv, min, max) != want) fails.Add($"RotationMax(advance {adv}, min {min}, max {max}) = {AppSettings.RotationMax(adv, min, max)}, want {want}");
        var under = new PlaylistSettings { OverrideGlobalSettings = true, SwitchWhenVideoEnds = true, IntervalSeconds = 50, MaxPlaySeconds = 20 };
        if (PlayerHelper.EffectiveRotation(g, under).Max != 50) fails.Add($"EffectiveRotation of a playlist's own maximum 20 under its minimum 50 = {PlayerHelper.EffectiveRotation(g, under).Max}, want 50");
        var gUnder = new AppSettings { GlobalSwitchWhenVideoEnds = true, GlobalIntervalSeconds = 40, GlobalMaxPlaySeconds = 10 };
        if (PlayerHelper.EffectiveRotation(gUnder, null).Max != 40) fails.Add($"EffectiveRotation of a global maximum 10 under the minimum 40 = {PlayerHelper.EffectiveRotation(gUnder, null).Max}, want 40");
        under.NormalizeRotation(); gUnder.NormalizeRotation();
        if ((under.MaxPlaySeconds, gUnder.GlobalMaxPlaySeconds) != (50, 40)) fails.Add($"NormalizeRotation left the maximums {(under.MaxPlaySeconds, gUnder.GlobalMaxPlaySeconds)}, want (50, 40)");
        // the kind a source is created with (`kind: image` | scene | video), which picks the item's rule in the player
        foreach (var (path, image, scene) in new[] { ("/x/a.mp4", false, false), ("/x/a.PNG", true, false), ("/x/b.webp", true, false),
                                                     ("/lib/workshop/900000001", false, true),
                                                     // an import keeps its source's extension (Helpers/ImportService.cs): a gif plays
                                                     // as a video (mpv loops it), so do the other containers
                                                     ("/lib/imported/g/g.gif", false, false), ("/lib/imported/w/w.webm", false, false),
                                                     ("/lib/imported/m/m.mkv", false, false) })
            if ((LiascapePlayerMedia.IsImagePath(path), PlayerHelper.IsScenePath(path)) != (image, scene))
                fails.Add($"{path}: image {LiascapePlayerMedia.IsImagePath(path)}, scene {PlayerHelper.IsScenePath(path)}, want image {image}, scene {scene}");
    }

    // ---- /health/features (FeatureHealth.Build): every missing piece → its feature not ok, with a reason ----------
    // A scene whose index entry this build can't read (kept as it is) crashes: SetMeta can't save the mark there, so it is
    // held for the run (LibraryService.MarkCrashed) and every reader sees it: rotations skip it, the item shows crashed,
    // Clear lifts it, and the index file is never written. In a private library (XDG_DATA_HOME), never the user's.
    private static void KeptEntryCrashAssertions(List<string> fails)
    {
        string tmp = Directory.CreateTempSubdirectory("liascape-selftest-kept-").FullName;
        string? was = Environment.GetEnvironmentVariable("XDG_DATA_HOME");
        try
        {
            Environment.SetEnvironmentVariable("XDG_DATA_HOME", tmp);
            if (!LibraryStore.Root.StartsWith(tmp, StringComparison.Ordinal))
            {
                fails.Add($"kept-entry crash: the library ({LibraryStore.Root}) is not under the private data dir: not run");
                return;
            }
            string dir = LibraryStore.SourceDir(LibraryStore.Imported), scene = Path.Combine(dir, "kc"), index = Path.Combine(dir, "index.json");
            Directory.CreateDirectory(scene);
            const string raw = "{\"kc\": {\"isScene\": true, \"addedAt\": \"2026-01-01T00:00:00Z\"}}\n";
            File.WriteAllText(index, raw);
            LibraryService.MarkCrashed(scene, null, out _);
            if (!LibraryService.HasCrashed(scene)) fails.Add("kept-entry crash: HasCrashed false after MarkCrashed");
            if (!PlayerHelper.IsSkippedPath(scene, scenesPlayable: true)) fails.Add("kept-entry crash: a rotation still picks the crashed scene");
            if (File.ReadAllText(index) != raw) fails.Add("kept-entry crash: the index file was written");
            // a trash that fails (its folder read-only, so it can't move) leaves the item in the library, and its mark
            if (Environment.IsPrivilegedProcess) fails.Add("kept-entry crash: run as root, whom a read-only folder doesn't stop: the failed trash proved nothing");
            else
            {
                File.SetUnixFileMode(scene, UnixFileMode.UserRead | UnixFileMode.UserExecute);
                bool threw = false;
                try { LibraryService.Trash(new LibraryItem { Title = "kc", VideoPath = scene, IsScene = true }, Path.Combine(tmp, "batch")); }
                catch (IOException) { threw = true; }
                File.SetUnixFileMode(scene, UnixFileMode.UserRead | UnixFileMode.UserWrite | UnixFileMode.UserExecute);
                if (!threw || !Directory.Exists(scene)) fails.Add("kept-entry crash: a folder that can't be moved was trashed");
                if (!LibraryService.HasCrashed(scene)) fails.Add("kept-entry crash: a trash that failed cleared the mark");
            }
            if (!LibraryService.ClearCrashed(scene)) fails.Add("kept-entry crash: Clear didn't clear the held mark");
            if (LibraryService.HasCrashed(scene) || PlayerHelper.IsSkippedPath(scene, scenesPlayable: true))
                fails.Add("kept-entry crash: still crashed / skipped after Clear");
        }
        finally
        {
            Environment.SetEnvironmentVariable("XDG_DATA_HOME", was);
            try { Directory.Delete(tmp, recursive: true); } catch { }
        }
    }

    private static void FeatureHealthAssertions(List<string> fails)
    {
        using var good = JsonDocument.Parse("""{"effects":{"ok":true,"reason":null},"vram":{"ok":true,"reason":null},"hwdec_interop":{"ok":true,"reason":null},"cover":{"ok":true,"reason":null,"source":"hyprland"},"scenes":{"ok":true,"reason":null},"automute":{"ok":true,"reason":null},"bus":{"ok":true,"reason":null,"state":"up"},"realtime":{"ok":true,"reason":null,"state":"on","scenes":[]}}""");
        using var bad = JsonDocument.Parse("""{"effects":{"ok":false,"reason":"no catalogue"},"vram":{"ok":false,"reason":"no VRAM measurement here"},"hwdec_interop":{"ok":null,"reason":null},"cover":{"ok":false,"reason":"no window-state source here (no compositor IPC) — \"Pause behind windows\" can't act","source":"unavailable"},"automute":{"ok":false,"reason":"the player's audio bus is down"},"bus":{"ok":false,"reason":"the player's audio bus is down (no session manager) — sources play on mpv's default device instead","state":"down"},"realtime":{"ok":false,"reason":"running without real-time scheduling: the sound of 1 scene (src1) (rtkit refused it) — audio can drop out while the CPU is busy; asking again in 12 s","state":"off","scenes":[{"id":"src1","off":1}]}}""");
        FeatureHealth.Feature F(List<FeatureHealth.Feature> l, string id) => l.FirstOrDefault(x => x.id == id) ?? new(id, id, null, "MISSING FEATURE", []);
        var all = FeatureHealth.Build(new(null, good.RootElement, (true, null), _ => true));
        foreach (var x in all) if (x.ok != true) fails.Add($"health (everything present): {x.id} ok={x.ok} ({x.reason})");
        var none = FeatureHealth.Build(new(null, bad.RootElement, (false, "liascape-scene-worker not found"), t => t is not ("pactl" or "playerctl" or "ffprobe")));
        void Want(string id, bool? ok, string? inReason, string affects)
        {
            var x = F(none, id);
            if (x.ok != ok) fails.Add($"health: {id} ok={x.ok}, want {ok}");
            if (inReason != null && !(x.reason ?? "").Contains(inReason)) fails.Add($"health: {id} reason \"{x.reason}\" lacks \"{inReason}\"");
            if (!x.affects.Contains(affects)) fails.Add($"health: {id} affects [{string.Join(",", x.affects)}], want {affects}");
        }
        Want("scenes", false, "liascape-scene-worker", "allowScenes");
        Want("transitions", false, "no catalogue", "globalTransitionEnabled");
        Want("vram", false, "VRAM", "limitVramPerScene");
        Want("hwdec-interop", null, null, "hwDec");
        Want("cover", false, "Pause behind windows", "pauseWhenCovered");
        // the audio bus: down → a warning with the reason (affects no setting row: the summary only); unknown with no answer
        if (F(none, "audio-bus").ok != false || !(F(none, "audio-bus").reason ?? "").Contains("default device") || F(none, "audio-bus").affects.Length != 0)
            fails.Add($"health: audio-bus with the bus down: ok={F(none, "audio-bus").ok} ({F(none, "audio-bus").reason}), affects [{string.Join(",", F(none, "audio-bus").affects)}]");
        // a scene's sound refused real-time: a warning naming the scene (no setting row); granted / no answer: no warning
        if (F(none, "realtime").ok != false || !(F(none, "realtime").reason ?? "").Contains("scene (src1)") || F(none, "realtime").affects.Length != 0)
            fails.Add($"health: realtime with a scene's sound refused: ok={F(none, "realtime").ok} ({F(none, "realtime").reason}), affects [{string.Join(",", F(none, "realtime").affects)}]");
        Want("auto-mute", false, "pactl", "autoMute");
        Want("mpris", false, "playerctl", "autoMuteOnlyIfMprisActive");
        Want("ffmpeg", false, "ffprobe", "normalizeAudio");
        if ((F(none, "auto-mute").reason ?? "").Contains("parec")) fails.Add("health: auto-mute names parec, which is present");
        if (!(F(none, "auto-mute").reason ?? "").Contains("only while the app is open")) fails.Add($"health: a player without automute doesn't say the app-closed limit: {F(none, "auto-mute").reason}");
        // the Signal: pactl / parec / playerctl all missing don't matter; MPRIS needs a session bus; no player ran → unknown
        var sig = FeatureHealth.Build(new(null, good.RootElement, (true, null), t => t is not ("pactl" or "parec" or "playerctl"), SessionBus: false));
        if (F(sig, "auto-mute").ok != true) fails.Add($"health: the Signal without pactl/parec: auto-mute ok={F(sig, "auto-mute").ok} ({F(sig, "auto-mute").reason})");
        if (F(sig, "mpris").ok != false || !(F(sig, "mpris").reason ?? "").Contains("session bus")) fails.Add($"health: the Signal without a session bus: mpris ok={F(sig, "mpris").ok} ({F(sig, "mpris").reason})");
        var sigBus = FeatureHealth.Build(new(null, good.RootElement, (true, null), t => t is not "playerctl"));
        if (F(sigBus, "mpris").ok != true) fails.Add($"health: the Signal with a session bus, no playerctl: mpris ok={F(sigBus, "mpris").ok} ({F(sigBus, "mpris").reason})");
        using var gateOn = JsonDocument.Parse("""{"automute":{"ok":null,"reason":null}}""");
        var unk = FeatureHealth.Build(new(null, gateOn.RootElement, (true, null), _ => false));
        if (F(unk, "realtime").ok != null || F(unk, "realtime").reason != null) fails.Add($"health: no answer: realtime ok={F(unk, "realtime").ok} ({F(unk, "realtime").reason}), want unknown without a reason");
        if (F(unk, "audio-bus").ok != null || F(unk, "audio-bus").reason != null) fails.Add($"health: no bus answer: audio-bus ok={F(unk, "audio-bus").ok} ({F(unk, "audio-bus").reason}), want unknown without a reason");
        if (F(unk, "auto-mute").ok != null || F(unk, "mpris").ok != null) fails.Add($"health: no player ran (the gate on): auto-mute ok={F(unk, "auto-mute").ok}, mpris ok={F(unk, "mpris").ok}, want unknown");
        // no player binary: AudioMonitor's tools decide auto-mute (pactl + parec, playerctl for MPRIS)
        var noTools = FeatureHealth.Build(new("liascape-player not found", null, (false, "liascape-player not found"), t => t is not ("parec" or "playerctl")));
        if (F(noTools, "auto-mute").ok != false || !(F(noTools, "auto-mute").reason ?? "").Contains("parec") || F(noTools, "mpris").ok != false)
            fails.Add($"health: no player, no parec/playerctl: auto-mute ok={F(noTools, "auto-mute").ok} ({F(noTools, "auto-mute").reason}), mpris ok={F(noTools, "mpris").ok}");
        var noBin = FeatureHealth.Build(new("liascape-player not found", null, (false, "liascape-player not found"), _ => true));
        if (F(noBin, "liascape-player").ok != false || noBin.Any(x => x.id == "vram" || x.id == "audio-bus" || x.id == "realtime")) fails.Add("health: a missing liascape-player → its feature false, no player-side features");
        // the only engine: no setting picks it, so its row marks none (the summary only), and it is always in use
        if (F(noBin, "liascape-player").affects.Length != 0) fails.Add($"health: liascape-player affects [{string.Join(",", F(noBin, "liascape-player").affects)}], want none");
        var d = new AppSettings();
        foreach (var (id, want) in new[] { ("auto-mute", false), ("mpris", false), ("scenes", false), ("ffmpeg", true), ("vram", true), ("hwdec-interop", true), ("cover", true), ("audio-bus", true), ("realtime", true), ("liascape-player", true) })
            if (FeatureHealth.InUse(id, d) != want) fails.Add($"health: InUse({id}) with the defaults = {!want}, want {want}");
        // "Show a tray icon": the helper found → ok; missing → a warning on its row naming liascape-tray, in use while the
        // setting is on (the default), out of the summary with it off
        if (F(all, "tray").ok != true || F(all, "tray").affects.Length != 1 || F(all, "tray").affects[0] != "showTrayIcon")
            fails.Add($"health: tray with its helper found: ok={F(all, "tray").ok}, affects [{string.Join(",", F(all, "tray").affects)}], want ok and [showTrayIcon]");
        var noTray = FeatureHealth.Build(new(null, good.RootElement, (true, null), _ => true, TrayMissing: "liascape-tray not found"));
        if (F(noTray, "tray").ok != false || !(F(noTray, "tray").reason ?? "").Contains("liascape-tray"))
            fails.Add($"health: no liascape-tray: tray ok={F(noTray, "tray").ok} ({F(noTray, "tray").reason}), want false naming liascape-tray");
        if (!FeatureHealth.InUse("tray", d) || FeatureHealth.InUse("tray", new AppSettings { ShowTrayIcon = false }))
            fails.Add("health: InUse(tray) should follow ShowTrayIcon");
        // a library index entry this build can't read: a warning naming its source, key and field (no setting row)
        var unread = FeatureHealth.Build(new(null, good.RootElement, (true, null), _ => true, IndexUnread: [("imported", "ibad", "addedAt")]));
        if (F(unread, "library-index") is var li && (li.ok != false || !(li.reason ?? "").Contains("imported/ibad") || !(li.reason ?? "").Contains("addedAt") || li.affects.Length != 0))
            fails.Add($"health: an unread index entry: library-index ok={li.ok} ({li.reason}), affects [{string.Join(",", li.affects)}], want false naming imported/ibad and addedAt");
        var aside = FeatureHealth.Build(new(null, good.RootElement, (true, null), _ => true, IndexNotJson: ["local"], IndexSetAside: ["imported/index.json.bad-20261220T000000Z"]));
        if (F(aside, "library-index") is var la && (la.ok != false || !(la.reason ?? "").Contains("local/index.json isn't JSON") || !(la.reason ?? "").Contains("imported/index.json.bad-")))
            fails.Add($"health: an index that isn't JSON / one set aside: library-index ok={la.ok} ({la.reason}), want false naming both");
        var cant = FeatureHealth.Build(new(null, good.RootElement, (true, null), _ => true, IndexUnreadable: ["motionbgs"]));
        if (F(cant, "library-index") is var lc && (lc.ok != false || !(lc.reason ?? "").Contains("motionbgs/index.json can't be read")))
            fails.Add($"health: an index that can't be read: library-index ok={lc.ok} ({lc.reason}), want false naming motionbgs/index.json");
    }

    // ---- the scene-renderer latch: the running player's word wins over a scene-check that started before it -------
    private static void RendererLatchAssertions(List<string> fails)
    {
        const string Missing = "The scene renderer is missing — rebuild or reinstall Liascape";
        var c = new LiascapePlayerClient("/nonexistent/liascape-selftest.sock") { AutoSpawn = false };
        long mark = c.PlayerWordMark();
        if (!c.ApplyNoPlayerWord(Missing, mark) || c.RendererMissing != Missing)
            fails.Add($"latch: with no player, scene-check's word should latch; got {c.RendererMissing ?? "null"}");
        // a scene-check starts with no player; a player comes up meanwhile and its hello says the renderer loads; the check ends
        mark = c.PlayerWordMark();
        c.ApplyPlayerWord(null);
        if (c.ApplyNoPlayerWord(Missing, mark) || c.RendererMissing != null)
            fails.Add($"latch: a scene-check started before the player's hello overwrote its word ({c.RendererMissing ?? "null"})");
        c.ApplyPlayerWord(Missing);
        if (c.RendererMissing != Missing) fails.Add("latch: the player's word didn't latch");
    }

    // ---- what a player is started with (`liascape restore` = a session start; a restart never is) --------------------
    private static void StartArgsAssertions(List<string> fails)
    {
        static string J(IEnumerable<string>? a) => a == null ? "null" : string.Join(" ", a);
        void Want(string what, IEnumerable<string>? got, string want) { if (J(got) != want) fails.Add($"{what}: `{J(got)}`, want `{want}`"); }
        const string sock = "/run/user/1/x/liascape-player.sock";
        Want("first start", LiascapePlayerClient.StartArgs(null, sock, true, false, false), "serve");
        Want("first start, own socket", LiascapePlayerClient.StartArgs(null, sock, false, false, false), $"serve --socket {sock}");
        Want("restore (boot)", LiascapePlayerClient.StartArgs(null, sock, true, true, true), "serve --restore --session-start");
        Want("restore, own socket", LiascapePlayerClient.StartArgs(null, sock, false, true, true), $"serve --socket {sock} --restore --session-start");
        Want("restore, no session start", LiascapePlayerClient.StartArgs(null, sock, true, true, false), "serve --restore");
        // a player that went away comes back with its own arguments + --restore, never as a session start
        var known = new List<string> { "serve", "--headless", "--ao", "null" };
        Want("known args", LiascapePlayerClient.StartArgs(known, sock, true, false, false), "serve --headless --ao null --restore");
        Want("known args, a switch follows", LiascapePlayerClient.StartArgs(known, sock, true, false, false, "outs:all"), "serve --headless --ao null --restore --switch-follows outs:all");
        Want("first start, a switch follows", LiascapePlayerClient.StartArgs(null, sock, true, false, false, "outs:all"), "serve");
        Want("known args × restore", LiascapePlayerClient.StartArgs(known, sock, true, true, true), "serve --headless --ao null --restore");
        // the restart plumbing (and a boot's --session-start) never survives into an upgrade's / a restart's arguments
        Want("supervisor argv", LiascapePlayerClient.UserServeArgs(["serve", "--headless", "--restore", "--session-start"]), "serve --headless");
        Want("child argv", LiascapePlayerClient.UserServeArgs(["serve", "--supervised", "--restarted", "3:1", "--ao", "null", "--session-start"]), "serve --ao null");
        Want("argv of a start for a switch", LiascapePlayerClient.UserServeArgs(["serve", "--headless", "--restore", "--switch-follows", "outs:all", "--ao", "null"]), "serve --headless --ao null");
        Want("not serve", LiascapePlayerClient.UserServeArgs(["ctl", "state"]), "null");
    }

    // ---- transition duration floor (0 = a cut; 1–49 ms allowed — the floor was 50) ----------------
    private static void TransitionDurationAssertions(List<string> fails)
    {
        static TransitionService.Config C(int min, int max) => new(true, ["fade"], min, max, false);
        foreach (var (min, max, want) in new[] { (0, 0, 0), (1, 0, 1), (20, 0, 20), (49, 0, 49), (-5, 0, 0), (600, 0, 600), (99999, 0, 10000) })
            if (TransitionService.PickDuration(C(min, max)) is var got && got != want) fails.Add($"PickDuration({min}, max {max}) = {got}, want {want}");
        for (int i = 0; i < 20; i++)
            if (TransitionService.PickDuration(C(30, 40)) is var r && (r < 30 || r > 40)) fails.Add($"PickDuration(30..40) = {r}");
    }

    // ---- MpvPropertyMap ----------------------------------------------------------------------
    private static void MapAssertions(List<string> fails)
    {
        void Num(object[] mpv, string prop, double want, double tol = 1e-3)
        {
            var t = MpvPropertyMap.Translate(mpv);
            string label = string.Join(" ", mpv);
            if (t == null) { fails.Add($"map `{label}` → null, want {prop}={want}"); return; }
            if (t.Value.prop != prop) { fails.Add($"map `{label}` → prop {t.Value.prop}, want {prop}"); return; }
            double got = Convert.ToDouble(t.Value.value, System.Globalization.CultureInfo.InvariantCulture);
            if (Math.Abs(got - want) > tol) fails.Add($"map `{label}` → {prop}={got}, want {want}±{tol}");
        }
        void Eq(object[] mpv, string prop, object want)
        {
            var t = MpvPropertyMap.Translate(mpv);
            string label = string.Join(" ", mpv);
            if (t == null) { fails.Add($"map `{label}` → null, want {prop}={want}"); return; }
            if (t.Value.prop != prop || !Equals(t.Value.value, want))
                fails.Add($"map `{label}` → {t.Value.prop}={t.Value.value}, want {prop}={want}");
        }
        Num(["set_property", "volume", 50], "gain.user", -18.0618);
        Num(["set_property", "volume", 100.0], "gain.user", 0);
        Num(["set_property", "volume", 0], "gain.user", -96);
        Eq(["set_property", "panscan", 0.0], "fit", "fit");
        Eq(["set_property", "panscan", 1.0], "fit", "fill");
        Eq(["set", "aid", "no"], "no_audio", true);
        Eq(["set", "aid", "auto"], "no_audio", false);
        Num(["set_property", "mute", true], "gain.mute", -96);
        Num(["set_property", "mute", false], "gain.mute", 0);
        Num(["set_property", "speed", 1.5], "speed", 1.5);
        Eq(["set_property", "pause", true], "player.paused", true);
        Eq(["set", "loop-file", "inf"], "loop", true);
        Eq(["set", "loop-file", "no"], "loop", false);
        Num(["set", "vf", "fps=30"], "fps_cap", 30);
        Num(["set", "vf", ""], "fps_cap", 0);
        Eq(["set", "hwdec", "vaapi"], "hwdec", "vaapi");
        Eq(["set", "cache", "no"], "cache", false);
        Eq(["set", "cache", "auto"], "cache", true);
        Num(["set", "demuxer-max-bytes", "20MiB"], "demuxer_max_mib", 20);
        Num(["set", "demuxer-max-back-bytes", "5MiB"], "demuxer_back_mib", 5);
        Eq(["set", "af", "loudnorm=I=-14"], "af", "loudnorm=I=-14");
        if (MpvPropertyMap.Translate(["set_property", "osd-level", 1]) != null)
            fails.Add("map `set_property osd-level 1` → non-null, want null (unknown)");
    }

    // ---- auto-mute excludes liascape-player's OWN streams (by ownership, not just by name) ------------
    private static void OwnershipAssertions(List<string> fails)
    {
        static string Block(string app, string pid, string node, string sink) =>
            $"7\n\tDriver: PipeWire\n\tSink: {sink}\n\tProperties:\n\t\tapplication.name = \"{app}\"\n" +
            $"\t\tapplication.process.id = \"{pid}\"\n\t\tnode.name = \"{node}\"\n";
        void Own(string label, string block, bool want)
        {
            bool got = LiascapePlayerMedia.IsOwnStream(block, playerPid: 4242, busSinkIndex: "57");
            if (got != want) fails.Add($"ownership {label}: got {got}, want {want}");
        }
        Own("by pid", Block("mpv", "4242", "mpv", "12"), true);
        Own("bus playback node", Block("x", "1", "liascape-player-bus.playback", "12"), true);
        Own("targets the bus sink", Block("x", "1", "y", "57"), true);
        Own("application.name liascape-player", Block("liascape-player", "1", "y", "12"), true);
        // a scene worker's own stream (its own process, its own app name here) — by node name
        Own("scene worker stream", Block("x", "1", "liascape-player-scene.src4", "12"), true);
        Own("another app", Block("Firefox", "1", "Firefox", "12"), false);
        // AudioMonitor counts every stream that isn't ours: a user's own mpv is foreign like any other app, ours by
        // ownership only. Guard for AudioMonitor.ParseStreams
        var listing = "Sink Input #" + Block("mpv", "77", "mpv", "12") + "Sink Input #" + Block("mpv", "4242", "mpv", "12").Replace("7\n", "8\n");
        var (listed, foreignIds) = AudioMonitor.ParseStreams(listing, b => LiascapePlayerMedia.IsOwnStream(b, playerPid: 4242, busSinkIndex: "57"));
        if (string.Join(",", listed.Order()) != "7,8" || string.Join(",", foreignIds) != "7")
            fails.Add($"ParseStreams: listed [{string.Join(",", listed.Order())}], foreign [{string.Join(",", foreignIds)}], want listed [7,8], foreign [7] (a user's mpv counts, the player's own doesn't)");
    }

    // ---- scenes under liascape-player (pure decisions + a scene's create props) ---------------------
    private static void SceneAdapterAssertions(List<string> fails)
    {
        // AppSettings → the player's GPU / VRAM props (the limit is 0 = off while its toggle is off)
        string G(AppSettings s) => string.Join(" ", LiascapePlayerMedia.GpuProps(s).Select(p => $"{p.prop}={p.value}"));
        foreach (var (s, want) in new (AppSettings, string)[] {
            (new AppSettings(), "scene_throttle=True scene_vram_limit_mib=0 scene_vram_stop_shows=last_frame vram_low_mode=stop scene_spare=False"),
            (new AppSettings { AutoThrottleScenes = false, LimitVramPerScene = true, SceneVramLimitMib = 1536, SceneVramStopShows = "nothing", VramLowMode = "pause" }, "scene_throttle=False scene_vram_limit_mib=1536 scene_vram_stop_shows=nothing vram_low_mode=pause scene_spare=False"),
            (new AppSettings { SceneVramLimitMib = 2048, SceneVramStopShows = "bogus", VramLowMode = "bogus" }, "scene_throttle=True scene_vram_limit_mib=0 scene_vram_stop_shows=last_frame vram_low_mode=stop scene_spare=False"),
            (new AppSettings { LimitVramPerScene = true, SceneVramLimitMib = 1, SceneVramStopShows = "NOTHING", VramLowMode = "off" }, "scene_throttle=True scene_vram_limit_mib=64 scene_vram_stop_shows=nothing vram_low_mode=off scene_spare=False"),
            (new AppSettings { VramLowMode = "switch" }, "scene_throttle=True scene_vram_limit_mib=0 scene_vram_stop_shows=last_frame vram_low_mode=switch scene_spare=False"),
            (new AppSettings { AllowScenes = true }, "scene_throttle=True scene_vram_limit_mib=0 scene_vram_stop_shows=last_frame vram_low_mode=stop scene_spare=True"),
            (new AppSettings { AllowScenes = true, SceneSpareWorker = false }, "scene_throttle=True scene_vram_limit_mib=0 scene_vram_stop_shows=last_frame vram_low_mode=stop scene_spare=False") })
            if (G(s) != want) fails.Add($"GpuProps → {G(s)}, want {want}");
        // the low-VRAM hold's words on the now-playing line: paused, `switch` mode's still, its lighter item (`vram.switched`
        // naming one) by the held item's title, else its file or folder name
        foreach (var (json, want) in new (string, string)[] {
                     ("""{"free_mib":3940,"needed_mib":4368}""", "Paused: low video memory — 3940 MB free, needs 4368 MB"),
                     ("""{"free_mib":800,"needed_mib":4368,"stand_in":"still","to":null}""", "Showing a still: low video memory — 800 MB free, needs 4368 MB"),
                     ("""{"from":"/nowhere/workshop/123/","to":"/nowhere/a.png"}""", "Switched to a lighter wallpaper: low video memory for 123") })
        {
            using var d = JsonDocument.Parse(json);
            var h = LiascapePlayerClient.VramSwitchOf(d.RootElement) ?? LiascapePlayerClient.VramHoldOf(d.RootElement);
            var got = h == null ? "null" : PlayerHelper.VramHoldMessage(h);
            if (got != want) fails.Add($"VramHoldMessage({json}) → {got}, want {want}");
        }
        // the cap is bounded by the card's VRAM (the player's `health.vram.total_mib`), else by 65536 MiB while it's unknown;
        // the setting keeps the larger value. Guard for Settings' "Video memory cap (MiB)" bound (probe-settings vram:capMax)
        foreach (var (mib, total, want) in new (int, int?, double)[] { (20000, 8192, 8192), (4096, 8192, 4096), (8192, 8192, 8192),
                     (100_000, null, 65536), (20000, null, 20000), (1_048_576, 24576, 24576) })
        {
            var got = LiascapePlayerMedia.GpuProps(new AppSettings { LimitVramPerScene = true, SceneVramLimitMib = mib }, total).First(p => p.prop == "scene_vram_limit_mib").value;
            if (!Equals(got, want)) fails.Add($"GpuProps: a {mib} MiB cap on a card of {total?.ToString() ?? "unknown"} MiB → {got}, want {want}");
        }
        // the total read from `hello.health` / `liascape-player health`: `vram.total_mib` when measured, else unknown
        foreach (var (json, want) in new (string?, int?)[] {
                     ("""{"vram":{"ok":true,"reason":null,"probe":"fake","total_mib":8192}}""", 8192),
                     ("""{"vram":{"ok":false,"reason":"no","probe":"none","total_mib":null}}""", null),
                     ("""{"vram":{"ok":null,"reason":null,"pending":true}}""", null),
                     ("""{"vram":{"ok":true,"reason":null,"probe":"nvml","total_mib":0}}""", null),
                     ("""{"effects":{"ok":true}}""", null), (null, null) })
        {
            using var d = json == null ? null : JsonDocument.Parse(json);
            var got = PlayerStatus.VramTotalOf(d?.RootElement);
            if (got != want) fails.Add($"VramTotalOf({json ?? "no answer"}) → {got?.ToString() ?? "null"}, want {want?.ToString() ?? "null"}");
        }
        // ScenesPlayable: AllowScenes × the player's `scene` capability (asked only with scene support on)
        foreach (var allow in new[] { false, true })
        foreach (var cap in new[] { false, true })
        {
            bool asked = false;
            bool got = PlayerStatus.ScenesPlayableFor(allow, () => { asked = true; return cap; });
            if (got != (allow && cap) || asked != allow)
                fails.Add($"ScenesPlayable(AllowScenes={allow}, scene capability={cap}) = {got} (capability asked: {asked}), want {allow && cap} (asked: {allow})");
        }
        // D6: a scene marked crashed is skipped unless whitelisted; a video never
        foreach (var crashed in new[] { false, true })
        foreach (var wl in new[] { false, true })
        {
            bool want = crashed && !wl;
            if (PlayerHelper.SkipScene(true, true, crashed, wl) != want) fails.Add($"D6: a playable scene crashed={crashed} whitelisted={wl}: skipped={!want}, want {want}");
            if (!PlayerHelper.SkipScene(true, false, crashed, wl)) fails.Add($"an unplayable scene (crashed={crashed}, whitelisted={wl}) must be skipped");
            if (PlayerHelper.SkipScene(false, true, crashed, wl) || PlayerHelper.SkipScene(false, false, crashed, wl)) fails.Add("a video must never be skipped");
        }
        // a scene folder's create props: kind scene, its preview image, no audio filter
        var dir = Path.Combine("/tmp", "lpst-scene-" + Guid.NewGuid().ToString("N")[..8], "workshop", "900000001");
        try
        {
            Directory.CreateDirectory(dir);
            File.WriteAllText(Path.Combine(dir, "project.json"), "{\"type\":\"scene\"}");
            File.WriteAllBytes(Path.Combine(dir, "preview.png"), [0x89, 0x50, 0x4e, 0x47]);
            var props = LiascapePlayerMedia.SourceProps(dir, new AppSettings { NormalizeAudio = true, Volume = 50 });
            string P(string k) => props.TryGetValue(k, out var v) ? v?.ToString() ?? "null" : "<absent>";
            if (P("kind") != "scene") fails.Add($"SourceProps(scene folder).kind = {P("kind")}, want scene");
            if (P("preview") != Path.Combine(dir, "preview.png")) fails.Add($"SourceProps(scene folder).preview = {P("preview")}, want its preview.png");
            if (P("af") != "") fails.Add($"SourceProps(scene folder).af = {P("af")}, want \"\" (no loudnorm on a scene)");
            if (props.TryGetValue("gain.user", out var gu) && Math.Abs(Convert.ToDouble(gu) - MpvPropertyMap.VolumeDb(50)) > 1e-3)
                fails.Add($"SourceProps(scene folder).gain.user = {gu}, want {MpvPropertyMap.VolumeDb(50):0.###} (Volume 50)");
            var vid = LiascapePlayerMedia.SourceProps(Path.Combine(dir, "x.mp4"), new AppSettings());
            if (vid["kind"] as string != "video" || vid.ContainsKey("preview")) fails.Add($"SourceProps(.mp4) = kind {vid["kind"]}, preview {(vid.ContainsKey("preview") ? "set" : "absent")}; want video, absent");
            // scene loudness: an unlearned scene opens at gain.normalize 0; a video never carries the slot (its af does it)
            if (P("gain.normalize") is var gn && (gn == "<absent>" || Math.Abs(Convert.ToDouble(props["gain.normalize"])) > 1e-9))
                fails.Add($"SourceProps(unlearned scene).gain.normalize = {gn}, want 0");
            if (vid.ContainsKey("gain.normalize")) fails.Add("SourceProps(.mp4) carries gain.normalize — a video normalizes through af");
            // an imported gif / webm / mkv keeps its own name (Helpers/ImportService.cs) and the player opens each as a video
            foreach (var f in new[] { "x.gif", "x.webm", "x.mkv" })
                if (LiascapePlayerMedia.SourceProps(Path.Combine(dir, f), new AppSettings())["kind"] as string is var k && k != "video")
                    fails.Add($"SourceProps({f}) = kind {k}; want video");
        }
        finally { try { Directory.Delete(Path.GetDirectoryName(Path.GetDirectoryName(dir))!, true); } catch { } }
        PresetSourceAssertions(fails);
        SceneLoudnessAssertions(fails);
        FontStandInAssertions(fails);
    }

    // A preset plays as its own scene source: its identity (`path`, its own preview) is its folder, the folder the worker
    // loads (`scene_dir`) its base's. The base lookup is the table's own (`loadDirOf`): the real one reads the library,
    // which the self-test never touches; the adapter IT § presets covers it end to end.
    private static void PresetSourceAssertions(List<string> fails)
    {
        var root = Path.Combine("/tmp", "lpst-preset-src-" + Guid.NewGuid().ToString("N")[..8]);
        try
        {
            string baseDir = Path.Combine(root, "workshop", "900000001"), presetDir = Path.Combine(root, "workshop", "910000101");
            Directory.CreateDirectory(baseDir); Directory.CreateDirectory(presetDir);
            File.WriteAllText(Path.Combine(baseDir, "project.json"), "{\"type\":\"scene\",\"file\":\"scene.json\",\"preview\":\"preview.png\"}");
            File.WriteAllBytes(Path.Combine(baseDir, "preview.png"), [0x89, 0x50, 0x4e, 0x47]);
            File.WriteAllText(Path.Combine(presetDir, "project.json"),
                "{\"dependency\":\"900000001\",\"preset\":{\"color\":\"0 0 1\"},\"preview\":\"preview.jpg\",\"title\":\"P\"}");
            File.WriteAllBytes(Path.Combine(presetDir, "preview.jpg"), [0xff, 0xd8, 0xff]);
            var s = new AppSettings();
            var p = LiascapePlayerMedia.SourceProps(presetDir, s, d => d == presetDir ? baseDir : d);
            string P(Dictionary<string, object?> m, string k) => m.TryGetValue(k, out var v) ? v?.ToString() ?? "null" : "<absent>";
            if (P(p, "path") != presetDir) fails.Add($"SourceProps(preset).path = {P(p, "path")}, want the preset's own folder");
            if (P(p, "kind") != "scene") fails.Add($"SourceProps(preset).kind = {P(p, "kind")}, want scene");
            if (P(p, "preview") != Path.Combine(presetDir, "preview.jpg")) fails.Add($"SourceProps(preset).preview = {P(p, "preview")}, want its own preview.jpg (never its base's)");
            if (P(p, "scene_dir") != baseDir) fails.Add($"SourceProps(preset).scene_dir = {P(p, "scene_dir")}, want its base's folder {baseDir}");
            var plain = LiascapePlayerMedia.SourceProps(baseDir, s, d => d);
            if (plain.ContainsKey("scene_dir")) fails.Add($"SourceProps(a plain scene) carries scene_dir {P(plain, "scene_dir")}: it loads its own folder");
            var gone = LiascapePlayerMedia.SourceProps(presetDir, s, _ => null);
            if (gone.ContainsKey("scene_dir")) fails.Add($"SourceProps(a preset whose base is gone) carries scene_dir {P(gone, "scene_dir")}");
        }
        catch (Exception e) { fails.Add($"preset source assertions threw {e.GetType().Name}: {e.Message}"); }
        finally { try { Directory.Delete(root, true); } catch { } }
    }

    // Scene loudness learned on first play (`scene.loudness` → LibMeta → `gain.normalize`): what's stored when, and
    // the gain the resolver gives a scene.
    // `scene.fonts` → the index entry (LiascapePlayerMedia.FontStandInsOf, LibraryService.MergeFontStandIns): parsed, stored
    // once, unchanged on a repeat, cleared by an empty report; a malformed event stores nothing
    private static void FontStandInAssertions(List<string> fails)
    {
        JsonElement Ev(string json) => JsonDocument.Parse(json).RootElement.Clone();
        var one = LiascapePlayerMedia.FontStandInsOf(Ev("{\"path\":\"/x\",\"stand_ins\":[{\"font\":\"Consolas\",\"shown\":\"Cascadia Mono\"},{\"font\":\"\",\"shown\":\"y\"}]}"));
        if (one is not [{ Font: "Consolas", Shown: "Cascadia Mono" }]) fails.Add($"FontStandInsOf → {JsonSerializer.Serialize(one)}, want one Consolas → Cascadia Mono (a nameless entry dropped)");
        if (LiascapePlayerMedia.FontStandInsOf(Ev("{\"path\":\"/x\"}")) != null) fails.Add("FontStandInsOf(no stand_ins) isn't null");
        var m = new LibMeta();
        if (!LibraryService.MergeFontStandIns(m, one ?? [])) fails.Add("MergeFontStandIns: the first report didn't change the entry");
        if (LibraryService.MergeFontStandIns(m, [new FontStandIn { Font = "Consolas", Shown = "Cascadia Mono" }])) fails.Add("MergeFontStandIns: the same report again changed the entry");
        if (!LibraryService.MergeFontStandIns(m, []) || m.FontStandIns != null) fails.Add($"MergeFontStandIns: an empty report didn't clear ({JsonSerializer.Serialize(m.FontStandIns)})");
        if (LibraryService.MergeFontStandIns(new LibMeta(), [])) fails.Add("MergeFontStandIns: an empty report on an empty entry changed it");
    }

    private static void SceneLoudnessAssertions(List<string> fails)
    {
        // MergeSceneLoudness (refined across plays, per audio configuration): the report covering
        // MORE audible seconds replaces its configuration's live measurement (state, seconds, partial); the applied I/TP
        // move only by ≥ 0.5 LU/dB
        var m = new LibMeta();
        JsonElement St(int n) => JsonSerializer.SerializeToElement(new { v = 1, first = 500, counts = new[] { n } });
        SceneLoudnessLive? Live(string fp = "") => LibraryService.SceneLoudnessEntryOf(m, fp)?.Live;
        void Merge(double lufs, double? peak, double secs, bool complete, (bool, bool) want, string what, JsonElement? state = null, string? key = null)
        {
            var got = LibraryService.MergeSceneLoudness(m, key, lufs, peak, secs, complete, state ?? St((int)(secs * 10)));
            if (got != want) fails.Add($"MergeSceneLoudness({what}) = {got}, want {want} (now I={m.LoudnessI}, TP={m.LoudnessTP}, live={JsonSerializer.Serialize(Live(key ?? m.SceneLoudnessFp ?? ""))})");
        }
        Merge(-30, -12, 25, false, (true, true), "first partial on an empty entry");
        if (m.LoudnessI != -30 || m.LoudnessTP != -12 || Live() is not { Partial: true, Seconds: 25 } l0 || m.LoudnessLRA != null
            || l0.State?.GetProperty("counts")[0].GetInt32() != 250)
            fails.Add($"a partial stored as I={m.LoudnessI} TP={m.LoudnessTP} live={JsonSerializer.Serialize(Live())} LRA={m.LoudnessLRA}");
        Merge(-31, -12, 22, false, (false, false), "a shorter report (two sources at once: the longer stays)");
        Merge(-28, -11, 40, false, (true, true), "a longer partial");
        Merge(-27, -10, 60, true, (true, true), "a complete one over a partial");
        if (m.LoudnessI != -27 || Live() is not { Partial: null, Seconds: 60 }) fails.Add($"complete stored as I={m.LoudnessI} live={JsonSerializer.Serialize(Live())}");
        Merge(-27.3, -9.8, 120, true, (true, false), "refined by 0.3 LU: stored, not applied");
        if (m.LoudnessI != -27 || m.LoudnessTP != -10 || Live() is not { Seconds: 120 } l1 || l1.State?.GetProperty("counts")[0].GetInt32() != 1200)
            fails.Add($"a sub-0.5 refinement: I={m.LoudnessI} TP={m.LoudnessTP} live={JsonSerializer.Serialize(Live())} (want I −27 TP −10 kept, s 120 + its state)");
        Merge(-27.6, -9.8, 180, true, (true, true), "refined to 0.6 LU from the applied value (drift accumulates)");
        if (m.LoudnessI != -27.6 || m.LoudnessTP != -10) fails.Add($"applied I={m.LoudnessI} TP={m.LoudnessTP}, want −27.6 / −10");
        Merge(-27.6, -9.0, 240, true, (true, true), "the peak rose ≥ 0.5 dB");
        if (m.LoudnessTP != -9.0) fails.Add($"TP {m.LoudnessTP}, want −9");
        Merge(-20, -5, 240, true, (false, false), "the same seconds again (a duplicate report)");
        Merge(-20, -5, 200, false, (false, false), "a shorter partial after a complete one");
        Merge(double.NegativeInfinity, null, 60, true, (false, false), "-inf (silence)");
        if (LibraryService.MergeSceneLoudness(new LibMeta(), null, double.NaN, null, 60, true) != (false, false)) fails.Add("MergeSceneLoudness(NaN) stored");
        if (LibraryService.MergeSceneLoudness(new LibMeta(), null, -20, null, 0, true) != (false, false)) fails.Add("MergeSceneLoudness(0 s) stored");
        if (LibraryService.SceneLoudnessSeedOf(m)?.GetProperty("counts")[0].GetInt32() != 2400) fails.Add("the seed = the current configuration's live state");
        // a video's ffmpeg measurement (all four fields) is never read as a scene's — and vice versa
        var sceneOnly = new LibMeta { LoudnessI = -20, LoudnessTP = -10 };
        if (sceneOnly.LoudnessLRA != null) fails.Add("a scene measurement must not look like a video's (LRA set)");

        // Per audio configuration (MergeSceneEstimate): the first
        // estimate hands an un-keyed measurement to its fingerprint; a new configuration jumps to its own value (its
        // estimate, never-played) and seeds from the estimate; its first live report takes over (0.5 LU rule vs the
        // estimate); toggled back, the first configuration's measurement applies again; an estimate never displaces a
        // live measurement; a report of a configuration that isn't current is stored and applies nothing.
        JsonElement Seed(int n) => JsonSerializer.SerializeToElement(new { v = 1, first = 600, counts = new[] { n } });
        SceneLoudnessEstimate Est(double? lufs, double? peak = null, int seed = 100) => new() { Lufs = lufs, PeakDbfs = peak, Seed = Seed(seed), Confidence = "high", Model = "lwe" };
        void MergeEst(string fp, SceneLoudnessEstimate e, (bool, bool) want, string what)
        {
            var got = LibraryService.MergeSceneEstimate(m, fp, e);
            if (got != want) fails.Add($"MergeSceneEstimate({what}) = {got}, want {want} (now fp={m.SceneLoudnessFp} I={m.LoudnessI} TP={m.LoudnessTP})");
        }
        MergeEst("A", Est(-25, -8), (true, false), "the first estimate of a measured scene: the un-keyed measurement is A's, it stays applied");
        if (m.SceneLoudnessFp != "A" || Live("A") is not { Seconds: 240 } || m.SceneLoudness!.ContainsKey("") || m.LoudnessI != -27.6)
            fails.Add($"un-keyed → A: fp={m.SceneLoudnessFp} A.live={JsonSerializer.Serialize(Live("A"))} keys={string.Join(",", m.SceneLoudness!.Keys)} I={m.LoudnessI}");
        if (LibraryService.SceneLoudnessInfoOf(m) is not { Estimated: false, Seconds: 240 }) fails.Add($"A's info: {LibraryService.SceneLoudnessInfoOf(m)}");
        MergeEst("B", Est(-18, -4), (true, true), "props changed → B (never played): jumps to B's estimate");
        if (m.LoudnessI != -18 || m.LoudnessTP != -4 || LibraryService.SceneLoudnessSeedOf(m)?.GetProperty("counts")[0].GetInt32() != 100
            || LibraryService.SceneLoudnessInfoOf(m) is not { Estimated: true, Seconds: null })
            fails.Add($"on B: I={m.LoudnessI} TP={m.LoudnessTP} seed={LibraryService.SceneLoudnessSeedOf(m)} info={LibraryService.SceneLoudnessInfoOf(m)}");
        Merge(-27.4, -9, 260, true, (true, false), "A's end report after the switch to B: stored under A, nothing applied", key: "A");
        if (Live("A")?.Seconds != 260 || m.LoudnessI != -18) fails.Add($"A's late report: A.live={JsonSerializer.Serialize(Live("A"))} I={m.LoudnessI}");
        Merge(-18.3, -4.2, 20, true, (true, false), "B's first live report, 0.3 LU from its estimate: live now, not applied", key: "B");
        if (LibraryService.SceneLoudnessInfoOf(m).Estimated != false || m.LoudnessI != -18) fails.Add($"B live: {LibraryService.SceneLoudnessInfoOf(m)} I={m.LoudnessI}");
        MergeEst("B", Est(-12, -1), (true, false), "a re-estimate of B never displaces B's live measurement");
        if (m.LoudnessI != -18 || LibraryService.SceneLoudnessSeedOf(m)?.GetProperty("counts")[0].GetInt32() != 200) fails.Add($"B re-estimated: I={m.LoudnessI} seed={LibraryService.SceneLoudnessSeedOf(m)}");
        MergeEst("A", Est(-25, -8), (true, true), "toggled back → A: its own measurement again");
        if (m.LoudnessI != -27.4 || m.LoudnessTP != -9 || LibraryService.SceneLoudnessSeedOf(m)?.GetProperty("counts")[0].GetInt32() != 2600)
            fails.Add($"back on A: I={m.LoudnessI} TP={m.LoudnessTP} seed={LibraryService.SceneLoudnessSeedOf(m)}");
        MergeEst("S", Est(null), (true, true), "a configuration with no sound: nothing applied");
        if (m.LoudnessI != null || m.LoudnessTP != null || LiascapePlayerMedia.SceneNormalizeDb(m, new AppSettings { NormalizeAudio = true }) != 0)
            fails.Add($"silent configuration: I={m.LoudnessI} TP={m.LoudnessTP}");
        m = new LibMeta();
        MergeEst("C", Est(-20, -6), (true, true), "a fresh scene's estimate is applied at once");
        if (m.LoudnessI != -20 || LibraryService.SceneLoudnessInfoOf(m) is not { Estimated: true, Lufs: -20 }) fails.Add($"fresh estimate: I={m.LoudnessI}");
        Merge(-23, -6, 60, true, (true, true), "its first live report (key-less: the current configuration's) moves ≥ 0.5 LU");
        if (Live("C")?.Seconds != 60 || m.LoudnessI != -23) fails.Add($"C live: {JsonSerializer.Serialize(Live("C"))} I={m.LoudnessI}");
        if (LibraryService.MergeSceneEstimate(m, "", Est(-1)) != (false, false)) fails.Add("an empty fingerprint stored");
        m = new LibMeta { SceneLoudness = new() { ["L"] = new SceneLoudnessEntry { Estimate = Est(-15, -3), } }, SceneLoudnessFp = "L" };
        m.SceneLoudness["L"].Estimate!.Confidence = "low";
        m.SceneLoudness["L"].Estimate!.Notes = ["two versions of one song play at once"];
        if (LibraryService.SceneLoudnessInfoOf(m).Note != "two versions of one song play at once") fails.Add("a low estimate's first note is the card's note");

        // Set once per play (docs/decisions.md § "Set scene normalization once per play"): WindowReached = the report that
        // completes the CURRENT configuration's first
        // window (before: no live measurement or a partial) — the one moment a live source's gain.normalize moves; every
        // later report only changes the next play's value
        m = new LibMeta();
        MergeEst("W", Est(-20, -10), (true, true), "W's estimate");
        void Reached(string? key, double lufs, double secs, bool complete, bool want, string what)
        {
            var got = LibraryService.MergeSceneLoudnessReport(m, key, lufs, -10, secs, complete, St((int)(secs * 10)));
            if (got.WindowReached != want) fails.Add($"WindowReached({what}) = {got.WindowReached}, want {want} ({got})");
        }
        Reached(null, -24, 30, false, false, "a partial (switched away early)");
        Reached(null, -24, 60, true, true, "the window completed over a partial");
        Reached(null, -26, 120, true, false, "a further window: refines the next play's value only");
        Reached(null, -26, 130, true, false, "the end of the play");
        MergeEst("X", Est(-18, -8), (true, true), "another configuration (a property commit)");
        Reached("W", -27, 190, true, false, "W's late report after the switch to X (not current)");
        Reached("X", -19, 60, true, true, "X's own window: X's play sets its normalization once");
        m = new LibMeta();
        Reached(null, -22, 60, true, true, "a scene never estimated: its first window");

        // PinNormalize: a live source keeps the gain.normalize it plays with; only a landing / a property commit's new
        // configuration (repin) or the user's normalization settings move it to the index's value
        var s14 = new AppSettings { NormalizeAudio = true, NormalizeTargetLufs = -14 };
        var p0 = LiascapePlayerMedia.PinNormalize(null, "/s", 3.0, 5.0, s14, repin: false);
        if (p0.Db != 3.0) fails.Add($"first sight pins what the source runs: {p0.Db}, want 3");
        if (LiascapePlayerMedia.PinNormalize(null, "/s", null, 5.0, s14, repin: false).Db != 5.0) fails.Add("first sight without a running value: the index's");
        if (LiascapePlayerMedia.PinNormalize(p0, "/s", 3.0, 7.5, s14, repin: false) is not { Db: 3.0 } kept || !ReferenceEquals(kept, p0))
            fails.Add("the index moved (a refinement): the play keeps its value");
        if (LiascapePlayerMedia.PinNormalize(p0, "/s", 3.0, 7.5, s14, repin: true).Db != 7.5) fails.Add("a window landing re-pins to the index");
        if (LiascapePlayerMedia.PinNormalize(p0, "/s", 3.0, -2.0, new AppSettings { NormalizeAudio = true, NormalizeTargetLufs = -23 }, repin: false).Db != -2.0)
            fails.Add("a target change re-pins to the index");
        if (LiascapePlayerMedia.PinNormalize(p0, "/s", 3.0, 0.0, new AppSettings { NormalizeAudio = false, NormalizeTargetLufs = -14 }, repin: false).Db != 0.0)
            fails.Add("normalization off re-pins (0)");
        if (LiascapePlayerMedia.PinNormalize(p0, "/other", 1.0, 9.0, s14, repin: false).Db != 1.0) fails.Add("a reused source id on another path: what it runs");

        // SceneNormalizeDb: target − I, never boosting the sample peak past −1.5 dBFS, clamped −60…+24; 0 when off / unlearned
        var on = new AppSettings { NormalizeAudio = true, NormalizeTargetLufs = -14 };
        (LibMeta? meta, AppSettings s, double want, string what)[] rows =
        [
            (new LibMeta { LoudnessI = -20, LoudnessTP = -20 }, on, 6.0, "−20 LUFS, peak −20 → +6"),
            (new LibMeta { LoudnessI = -30, LoudnessTP = -6 }, on, 4.5, "boost capped by the peak: −1.5 − (−6)"),
            (new LibMeta { LoudnessI = -10, LoudnessTP = -1 }, on, -4.0, "a loud scene is turned down (no cap)"),
            (new LibMeta { LoudnessI = -30 }, on, 16.0, "no peak known → target − I"),
            (new LibMeta { LoudnessI = -120, LoudnessTP = -100 }, on, 24.0, "clamped at +24"),
            (new LibMeta { LoudnessI = 40, LoudnessTP = 0 }, on, -54.0, "turned down far"),
            (new LibMeta { LoudnessI = -20, LoudnessTP = -20 }, new AppSettings { NormalizeAudio = false, NormalizeTargetLufs = -14 }, 0.0, "normalization off"),
            (new LibMeta(), on, 0.0, "not learned yet"),
            (null, on, 0.0, "no index entry"),
            (new LibMeta { LoudnessI = -20, LoudnessTP = -20 }, new AppSettings { NormalizeAudio = true, NormalizeTargetLufs = -23, NoAudio = true }, -3.0, "NoAudio keeps it (silent anyway)"),
        ];
        foreach (var (meta, s, want, what) in rows)
        {
            double got = LiascapePlayerMedia.SceneNormalizeDb(meta, s);
            if (Math.Abs(got - want) > 1e-6) fails.Add($"SceneNormalizeDb({what}) = {got}, want {want}");
        }
    }

    // ---- scene user properties (SceneProperties): parsing, values, conditions, encodings ------
    // A project.json with the corpus's odd cases (96 SFW scenes surveyed: a BOM, untyped / "Text" HTML labels,
    // `ui_*` keys, combo values as numbers, slider fraction false, 0–255 colours, conditions with || ( ) ! and a
    // stray `=`, usershortcut / scenetexture, order vs index, a trailing comma); then — when the SFW Workshop
    // folder exists (read-only) — every real scene's properties: parse, defaults round-trip, conditions parse.
    private static void ScenePropertyAssertions(List<string> fails, string corpus)
    {
        const string pj = "﻿{\"type\":\"Scene\",\"general\":{\"properties\":{"
            + "\"schemecolor\":{\"order\":0,\"text\":\"ui_browse_properties_scheme_color\",\"type\":\"color\",\"value\":\"0.5 0.25 1\"},"
            + "\"clock\":{\"order\":101,\"text\":\"<hr><h4>Show clock</h4><hr>\",\"type\":\"bool\",\"value\":true},"
            + "\"style\":{\"order\":102,\"text\":\"Style\",\"type\":\"combo\",\"value\":2,\"options\":[{\"label\":\"A\",\"value\":1},{\"label\":\"B\",\"value\":2},{\"label\":\"C &amp; D\",\"value\":\"x\"}],\"condition\":\"clock.value\"},"
            + "\"bars\":{\"order\":103,\"text\":\"Bar Count\",\"type\":\"slider\",\"value\":64,\"min\":16,\"max\":64,\"fraction\":false,\"condition\":\"clock.value && style.value == 2\"},"
            + "\"opacity\":{\"order\":104,\"text\":\"Opacity\",\"type\":\"slider\",\"value\":0.85,\"min\":0,\"max\":1,\"step\":0.01,\"precision\":3,\"fraction\":true,\"condition\":\"(clock.value || style.value == 'x') && !hidden.value\"},"
            + "\"name\":{\"index\":5,\"text\":\"Name\",\"type\":\"textinput\",\"value\":\"YOURNAME\"},"
            + "\"hdr\":{\"order\":99,\"text\":\"<a href='https://x'><img src='https://y'></a>\"},"
            + "\"lbl\":{\"order\":98,\"text\":\"<p>Info&nbsp;text</p>\",\"type\":\"Text\"},"
            + "\"grp\":{\"order\":97,\"text\":\"Clock\",\"type\":\"group\",\"value\":\"\"},"
            + "\"launch\":{\"order\":110,\"text\":\"‎ ‎ <small>#1</small>\",\"type\":\"usershortcut\",\"value\":\"\"},"
            + "\"tex\":{\"order\":111,\"text\":\"Custom\",\"type\":\"scenetexture\",\"value\":\"\"},"
            + "\"tint\":{\"order\":112,\"text\":\"Tint\",\"type\":\"color\",\"value\":\"255 0 0\",\"condition\":\"rain.value=true\"},"
            + "\"weird\":{\"order\":113,\"text\":\"W\",\"type\":\"hologram\",\"value\":1},"
            + "}}}";
        var props = SceneProperties.Parse(pj);
        SceneProp? P(string n) => props.FirstOrDefault(p => p.Name == n);
        string order = string.Join(",", props.Select(p => p.Name));
        const string wantOrder = "schemecolor,name,grp,lbl,clock,style,bars,opacity,launch,tex,tint,weird";
        if (order != wantOrder) fails.Add($"scene props order {order}, want {wantOrder} (`order`, else `index`; \"hdr\": an image-only label is dropped)");
        void Is(string n, string type, string label, bool editable, string? def)
        {
            if (P(n) is not { } p) { fails.Add($"scene prop {n}: missing"); return; }
            var d = p.Default?.ToJsonString();
            if (p.Type != type || p.Label != label || p.Editable != editable || d != def)
                fails.Add($"scene prop {n}: type {p.Type} label \"{p.Label}\" editable {p.Editable} default {d}; want {type} \"{label}\" {editable} {def}");
        }
        Is("schemecolor", "color", "Scheme color", true, "\"0.5 0.25 1\"");
        Is("clock", "bool", "Show clock", true, "true");
        Is("style", "combo", "Style", true, "\"2\"");
        Is("bars", "slider", "Bar Count", true, "64");
        Is("opacity", "slider", "Opacity", true, "0.85");
        Is("name", "textinput", "Name", true, "\"YOURNAME\"");
        Is("lbl", "text", "Info text", false, null);
        Is("grp", "group", "Clock", false, null);
        Is("launch", "usershortcut", "#1", false, null);
        Is("tex", "scenetexture", "Custom", true, "\"\"");
        Is("tint", "color", "Tint", true, "\"1 0 0\""); // a 0–255 colour → 0–1
        Is("weird", "hologram", "W", false, null);
        if (P("style")?.Options is not { } so || string.Join("|", so.Select(o => $"{o.Label}={o.Value}")) != "A=1|B=2|C & D=x")
            fails.Add($"combo options {string.Join("|", P("style")?.Options?.Select(o => $"{o.Label}={o.Value}") ?? [])}, want A=1|B=2|C & D=x");
        if (P("bars") is { Fraction: true } || P("opacity") is not { Precision: 3, Step: 0.01 })
            fails.Add("slider fraction/precision/step not parsed");
        if (P("launch")?.Unsupported == null || P("tex")?.Unsupported != null) fails.Add("a usershortcut needs an unsupported reason; a scenetexture is editable");
        if (SceneProperties.Parse("{not json").Count != 0 || SceneProperties.Parse("{\"general\":{\"properties\":[1]}}").Count != 0)
            fails.Add("a malformed project.json must parse to no properties, never throw");

        // values: Coerce (UI → WE encoding), ToPlayer (→ scene_props)
        void Co(string n, string json, string? want, string? player = null)
        {
            var p = P(n)!;
            var (v, err) = SceneProperties.Coerce(p, JsonDocument.Parse(json).RootElement);
            var got = err != null ? null : v?.ToJsonString();
            if (got != want) { fails.Add($"Coerce({n}, {json}) = {got ?? "error: " + err}, want {want ?? "an error"}"); return; }
            if (v == null) return;
            var pl = JsonSerializer.Serialize(SceneProperties.ToPlayer(p, v));
            if (player != null && pl != player) fails.Add($"ToPlayer({n}, {got}) = {pl}, want {player}");
        }
        Co("clock", "false", "false", "false");
        Co("clock", "\"1\"", "true", "true");
        Co("clock", "\"maybe\"", null);
        Co("bars", "70", "64", "64");            // clamped to max
        Co("bars", "20.6", "21", "21");          // fraction false → whole
        Co("opacity", "\"0.5\"", "0.5", "0.5");
        Co("opacity", "\"x\"", null);
        Co("schemecolor", "\"#ff8000\"", "\"1 0.501961 0\"", "[1,0.501961,0]");
        Co("schemecolor", "[0, 1, 0]", "\"0 1 0\"", "[0,1,0]");
        Co("schemecolor", "\"0 128 255\"", "\"0 0.501961 1\"");
        Co("schemecolor", "\"red\"", null);
        Co("style", "1", "\"1\"", "\"1\"");
        Co("style", "\"x\"", "\"x\"", "\"x\"");
        Co("style", "\"3\"", null);
        Co("name", "\"Ada\"", "\"Ada\"", "\"Ada\"");
        Co("name", "5", null);
        if (SceneProperties.Coerce(P("launch")!, JsonDocument.Parse("\"x\"").RootElement).Error == null) fails.Add("a usershortcut must refuse a value");
        if (!SceneProperties.SameValue(P("schemecolor")!, System.Text.Json.Nodes.JsonValue.Create("0.5 0.25 1.0"), P("schemecolor")!.Default))
            fails.Add("SameValue: \"0.5 0.25 1.0\" vs the default \"0.5 0.25 1\" must be equal");

        // conditions over the effective values (defaults here: clock true, style "2", hidden unknown)
        var eff = SceneProperties.Effective(props, null);
        void Vis(string? cond, bool want, Dictionary<string, System.Text.Json.Nodes.JsonNode?>? vals = null)
        {
            bool got = SceneProperties.Visible(cond, vals ?? eff);
            if (got != want) fails.Add($"Visible(\"{cond}\") = {got}, want {want}");
        }
        Vis(null, true);
        Vis("clock.value", true);
        Vis("clock.value && style.value == 2", true);       // combo key "2" == 2 (loose)
        Vis("style.value === 2", false);                     // strict: "2" !== 2
        Vis("style.value == \"2\" && bars.value >= 64", true);
        Vis("(clock.value || style.value == 'x') && !hidden.value", true);
        Vis("!clock.value", false);
        Vis("!dibu.value==0", false);                        // (!undefined) == 0 → true == 0 → false
        Vis("clock.value == true", true);
        Vis("clock.value == false", false);
        Vis("raineffects.value=true", true);                  // WE's JS: an assignment → its value
        Vis("false", false);
        Vis("opacity.value < 0.5 || opacity.value > 0.8", true);
        Vis("clock.value &&", true);                          // unparseable → shown
        Vis("clock. value == true && style .value == 2", true); // JS allows whitespace around `.` (corpus)
        Vis("ds+media.value", true);                          // a bare identifier (a ReferenceError in JS) → shown
        Vis("clock.value + 1 == 2", true);                    // true + 1 == 2
        if (SceneProperties.ConditionParses("a.value &&") || !SceneProperties.ConditionParses("ds+media.value"))
            fails.Add("ConditionParses: syntax only (a bare identifier parses, a dangling && doesn't)");
        var off = new Dictionary<string, System.Text.Json.Nodes.JsonNode?>(eff) { ["clock"] = false };
        Vis("clock.value && style.value == 2", false, off);
        Vis("sds.value && (clock.value || date.value)", false, off);

        PresetLayerAssertions(fails, props);

        // the player's map, only for overrides that name an editable property
        var dir = Path.Combine("/tmp", "lpst-props-" + Guid.NewGuid().ToString("N")[..8]);
        try
        {
            Directory.CreateDirectory(dir);
            File.WriteAllText(Path.Combine(dir, "project.json"), pj);
            var ov = new Dictionary<string, JsonElement>
            {
                ["clock"] = JsonDocument.Parse("false").RootElement, ["schemecolor"] = JsonDocument.Parse("\"0 1 0\"").RootElement,
                ["launch"] = JsonDocument.Parse("\"x\"").RootElement, ["gone"] = JsonDocument.Parse("1").RootElement,
            };
            var map = JsonSerializer.Serialize(SceneProperties.PlayerMap(dir, ov));
            if (map != "{\"clock\":false,\"schemecolor\":[0,1,0]}") fails.Add($"PlayerMap = {map}, want {{\"clock\":false,\"schemecolor\":[0,1,0]}}");
            if (JsonSerializer.Serialize(SceneProperties.PlayerDefault(dir, "schemecolor")) != "[0.5,0.25,1]") fails.Add("PlayerDefault(schemecolor) wrong");
        }
        finally { try { Directory.Delete(dir, true); } catch { } }

        // the real corpus (read-only; skipped without it) — never a copy elsewhere
        if (!Directory.Exists(corpus)) return;
        int scenes = 0, n = 0, conds = 0;
        foreach (var d in Directory.EnumerateDirectories(corpus))
        {
            var f = Path.Combine(d, "project.json");
            string text;
            try { text = File.ReadAllText(f); } catch { continue; }
            if (!text.Contains("\"scene\"", StringComparison.OrdinalIgnoreCase)) continue;
            List<SceneProp> ps;
            try { ps = SceneProperties.Parse(text); } catch (Exception e) { fails.Add($"corpus {Path.GetFileName(d)}: Parse threw {e.Message}"); continue; }
            scenes++;
            foreach (var p in ps)
            {
                n++;
                if (p.Condition is { } c) { conds++; if (!SceneProperties.ConditionParses(c)) fails.Add($"corpus {Path.GetFileName(d)}/{p.Name}: condition \"{c}\" doesn't parse"); }
                if (!p.Editable) continue;
                var (v, err) = SceneProperties.Coerce(p, JsonSerializer.SerializeToElement(p.Default));
                if (err != null || !SceneProperties.SameValue(p, v, p.Default))
                    fails.Add($"corpus {Path.GetFileName(d)}/{p.Name} ({p.Type}): default {p.Default?.ToJsonString()} doesn't round-trip ({err})");
            }
        }
        Console.WriteLine($"scene properties corpus: {scenes} project.json, {n} properties, {conds} conditions — all parsed");
    }

    // ---- a file the user picks for a scene's picture slot (SceneFiles: the store, its checks, its release; SceneProperties'
    // scenetexture values) -------------------------------------------------------------------------------------------------
    private static void SceneFileAssertions(List<string> fails)
    {
        var root = Path.Combine("/tmp", "lpst-scenefiles-" + Guid.NewGuid().ToString("N")[..8]);
        var was = SceneFiles.TestRoot;
        try
        {
            string store = Path.Combine(root, "store"), picks = Path.Combine(root, "picks"), scene = Path.Combine(root, "scene");
            Directory.CreateDirectory(picks);
            Directory.CreateDirectory(scene);
            SceneFiles.TestRoot = store;
            string P(string n) => Path.Combine(picks, n);
            byte[] png = [0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0, 0, 0, 13, (byte)'I', (byte)'H', (byte)'D', (byte)'R'];
            File.WriteAllBytes(P("tint.png"), png);
            File.WriteAllBytes(P("Blink.GIF"), System.Text.Encoding.ASCII.GetBytes("GIF89a\x02\0\x02\0\x80\0\0;"));
            File.WriteAllBytes(P("clip.mp4"), [0, 0, 0, 0x18, (byte)'f', (byte)'t', (byte)'y', (byte)'p', (byte)'i', (byte)'s', (byte)'o', (byte)'m', 0, 0, 2, 0]);
            File.WriteAllText(P("notes.png"), "not a picture at all");
            File.WriteAllBytes(P("pic.webp"), System.Text.Encoding.ASCII.GetBytes("RIFF\x24\0\0\0WEBPVP8 "));
            File.WriteAllBytes(P("noext"), png);
            Directory.CreateDirectory(P("dir.png"));
            using (var big = File.Create(P("big.png"))) { big.Write(png); big.SetLength(SceneFiles.MaxPictureBytes + 1); }

            void Took(string what, string name, bool video, string? wantError)
            {
                var (path, err) = SceneFiles.Take(P(name), video);
                if (wantError != null) { if (err != wantError) fails.Add($"scene file {what}: {path ?? err}, want \"{wantError}\""); return; }
                if (err != null || path == null) { fails.Add($"scene file {what}: refused ({err})"); return; }
                if (Path.GetDirectoryName(Path.GetDirectoryName(path)) != store || Path.GetFileName(path) != name
                    || !File.ReadAllBytes(path).SequenceEqual(File.ReadAllBytes(P(name))) || !SceneFiles.IsStored(path))
                    fails.Add($"scene file {what}: {path} isn't the file's own copy in a pick folder of the store");
            }
            Took("a PNG", "tint.png", false, null);
            Took("a GIF (any case)", "Blink.GIF", false, null);
            // 253 bytes in 87 characters: a name the file system takes, with no room for a longer one made from it
            string longest = new string('界', 83) + ".png";
            File.WriteAllBytes(P(longest), png);
            Took("a name as long as a file's can be", longest, false, null);
            Took("a video where the scene takes one", "clip.mp4", true, null);
            Took("a video where the scene takes a picture", "clip.mp4", false, "this scene takes a picture here, not a video");
            Took("a WebP", "pic.webp", true,
                "WEBP files don't load in a scene: pick a PNG, JPEG or GIF picture, or an MP4, M4V, WebM, MKV or MOV video");
            Took("text named .png", "notes.png", false, "not a picture: its contents aren't a PNG, JPEG or GIF");
            Took("a folder named .png", "dir.png", false, "not a regular file");
            Took("a missing file", "none.png", false, "the file isn't there");
            Took("a file without an extension", "noext", false, "a file without a type: pick a PNG, JPEG or GIF picture");
            Took("a picture over the core's 64 MiB", "big.png", false, "over 64 MiB: too big for a scene's picture");
            if (SceneFiles.Take("tint.png", false).Error != "not a file's full path") fails.Add("scene file: a relative path must be refused");
            // the copy is what counts: a picture that grows past the cap between the checks and the copy is refused too
            File.WriteAllBytes(P("grows.png"), png);
            SceneFiles.BeforeCopy = s => { if (s == P("grows.png")) { using var f = File.OpenWrite(s); f.SetLength(SceneFiles.MaxPictureBytes + 1); } };
            try { Took("a picture that grows past 64 MiB while it is copied", "grows.png", false, "over 64 MiB: too big for a scene's picture"); }
            finally { SceneFiles.BeforeCopy = null; }
            if (Directory.GetDirectories(store).Length != 4)
                fails.Add($"scene files: {Directory.GetDirectories(store).Length} pick folders, want 4 (a refusal leaves nothing behind)");

            // only a copy the store made counts as a picked file
            var tint = SceneFiles.Take(P("tint.png"), false).Path!;
            var tintDir = Path.GetDirectoryName(tint)!;
            File.WriteAllBytes(Path.Combine(tintDir, ".part-tint.png"), png);
            File.WriteAllBytes(Path.Combine(store, "loose.png"), png);
            var linkDir = Path.Combine(store, "linkdir00000");
            Directory.CreateDirectory(linkDir);
            File.CreateSymbolicLink(Path.Combine(linkDir, "out.png"), P("tint.png"));
            foreach (var (path, why) in new[]
            {
                (P("tint.png"), "a file outside the store"), (Path.Combine(store, "loose.png"), "a file not in a pick folder"),
                (Path.Combine(linkDir, "out.png"), "a link in the store to a file outside it"),
                (Path.Combine(tintDir, "..", Path.GetFileName(tintDir), "tint.png"), "a path through .."),
                (Path.Combine(tintDir, ".part-tint.png"), "a half-copied file"), ("", "an empty value"), ("store/x/tint.png", "a relative path"),
            })
                if (SceneFiles.IsStored(path)) fails.Add($"scene file: {why} ({path}) must not count as a picked file");

            // a scenetexture is editable: "" (none: the slot's own texture), the scene's own default, or a picked file
            const string pj = "{\"type\":\"scene\",\"general\":{\"supportsvideo\":true,\"properties\":{"
                + "\"pic\":{\"order\":1,\"text\":\"Picture\",\"type\":\"scenetexture\",\"value\":\"\"},"
                + "\"own\":{\"order\":2,\"text\":\"Own\",\"type\":\"scenetexture\",\"value\":\"materials/own\"},"
                + "\"abs\":{\"order\":3,\"text\":\"Abs\",\"type\":\"scenetexture\",\"value\":\"/etc/hosts.png\"},"
                + "\"doc\":{\"order\":4,\"text\":\"Doc\",\"type\":\"file\",\"value\":\"\"},"
                + "\"dir\":{\"order\":5,\"text\":\"Dir\",\"type\":\"directory\",\"value\":\"\"}}}}";
            File.WriteAllText(Path.Combine(scene, "project.json"), pj);
            var props = SceneProperties.Parse(pj);
            SceneProp Q(string n) => props.First(p => p.Name == n);
            if (Q("pic") is not { Editable: true, Unsupported: null, TakesVideo: true } pic || pic.Default?.GetValue<string>() != "")
                fails.Add("a scenetexture: editable, \"\" by default, a video taken where general.supportsvideo is true");
            if (SceneProperties.Parse(pj.Replace("\"supportsvideo\":true,", "")).First(p => p.Name == "pic").TakesVideo)
                fails.Add("a scenetexture of a scene without general.supportsvideo takes no video");
            if (Q("doc").Unsupported != "a web wallpaper's file — a scene can't read it"
                || Q("dir").Unsupported != "a web wallpaper's folder — a scene can't read it" || Q("doc").Editable || Q("dir").Editable)
                fails.Add($"file / directory: not editable, with why ({Q("doc").Unsupported} / {Q("dir").Unsupported})");
            var clip = SceneFiles.Take(P("clip.mp4"), true).Path!;
            void Co(string n, string json, string? want, List<SceneProp>? over = null)
            {
                var p = (over ?? props).First(x => x.Name == n);
                var (v, err) = SceneProperties.Coerce(p, JsonDocument.Parse(json).RootElement);
                var got = err != null ? null : v?.GetValue<string>();
                if (got != want) fails.Add($"Coerce({n}, {json}) = {got ?? "error: " + err}, want {want ?? "an error"}");
            }
            string J(string s) => JsonSerializer.Serialize(s);
            Co("pic", "\"\"", "");
            Co("pic", J(tint), tint);
            Co("pic", J(clip), clip);
            Co("pic", J(P("tint.png")), null);               // the user's own file: only through a pick (its copy)
            Co("pic", J(Path.Combine(linkDir, "out.png")), null);
            Co("pic", "5", null);
            Co("own", "\"materials/own\"", "materials/own"); // its own default round-trips (a reset)
            Co("own", "\"materials/other\"", null);
            Co("pic", J(clip), null, SceneProperties.Parse(pj.Replace("\"supportsvideo\":true,", "")));
            string Map(string? v) => JsonSerializer.Serialize(SceneProperties.PlayerMap(props,
                v == null ? null : new Dictionary<string, JsonElement> { ["pic"] = JsonDocument.Parse(J(v)).RootElement }));
            if (Map(tint) != JsonSerializer.Serialize(new Dictionary<string, string> { ["pic"] = tint })) fails.Add($"PlayerMap sends a picked file: {Map(tint)}");
            if (Map(P("tint.png")) != "{}") fails.Add($"PlayerMap sends a file that isn't a pick: {Map(P("tint.png"))}");
            if (Map(null) != "{}") fails.Add($"PlayerMap sends a scene's own scenetexture defaults: {Map(null)}");
            // a reset sends the default, never a scene's own absolute path (the core is told only of files Liascape checked)
            foreach (var (n, want) in new[] { ("pic", ""), ("own", "materials/own"), ("abs", "") })
                if (SceneProperties.PlayerDefault(scene, n) as string != want)
                    fails.Add($"PlayerDefault({n}) = {SceneProperties.PlayerDefault(scene, n)}, want \"{want}\"");
            // the row: the picked file's name and kind, what the picker offers
            var rows = JsonSerializer.SerializeToElement(SceneProperties.Describe(scene,
                new Dictionary<string, JsonElement> { ["pic"] = JsonDocument.Parse(J(tint)).RootElement }));
            var row = rows.EnumerateArray().First(r => r.GetProperty("name").GetString() == "pic");
            var file = row.GetProperty("file");
            if (file.GetProperty("path").GetString() != tint || file.GetProperty("name").GetString() != "tint.png"
                || file.GetProperty("kind").GetString() != "picture" || file.GetProperty("missing").GetBoolean()
                || string.Join(",", row.GetProperty("accepts").EnumerateArray().Select(x => x.GetString())) != "png,jpg,jpeg,gif,mp4,m4v,webm,mkv,mov")
                fails.Add($"Describe's picked file: {row}");
            var ownRow = rows.EnumerateArray().First(r => r.GetProperty("name").GetString() == "own").GetProperty("file");
            if (ownRow.GetProperty("kind").GetString() != "scene" || ownRow.GetProperty("path").ValueKind != JsonValueKind.Null)
                fails.Add($"Describe's scene-own texture: {ownRow}");

            // a release deletes the copies it is given, unless something names them still or that can't be told; a copy it
            // isn't given stays though nothing names it, and a link in the store is never followed
            var outLink = Path.Combine(store, "outlink00000");
            Directory.CreateSymbolicLink(outLink, picks);
            string gone = SceneFiles.Take(P("tint.png"), false).Path!, unused = SceneFiles.Take(P("tint.png"), false).Path!;
            var before = Directory.GetFileSystemEntries(store).ToHashSet();
            int none = SceneFiles.Release([gone, tint], () => null) + SceneFiles.Release([], () => []);
            if (none != 0 || !before.SetEquals(Directory.GetFileSystemEntries(store)))
                fails.Add("Release deleted a copy while who names it couldn't be told, or one it wasn't given");
            int released = SceneFiles.Release([gone, tint, P("tint.png"), Path.Combine(outLink, "tint.png"), Path.Combine(store, "loose.png")], () => [tint]);
            before.Remove(Path.GetDirectoryName(gone)!);
            if (released != 1 || !before.SetEquals(Directory.GetFileSystemEntries(store)) || !File.Exists(tint) || !File.Exists(unused) || !File.Exists(P("tint.png")))
                fails.Add($"Release([gone, tint, …]) with tint still named deleted {released}, left {string.Join(",", Directory.GetFileSystemEntries(store).Select(Path.GetFileName))}: want only gone's folder deleted");

            // a trash or its Undo landing while a release reads keeps the pick: each moves the item's override in two
            // steps (LibraryService.Trash: the trash's saved entry, then out of the index; RestoreBatch: back in the
            // index, then the batch deleted), either step after any of the release's reads
            foreach (var undo in new[] { false, true })
                for (int a = 0; a <= 3; a++)
                    for (int b = a; b <= 3; b++)
                    {
                        bool inIndex = !undo, inTrash = undo;
                        int reads = 0;
                        void Moved()
                        {
                            reads++;
                            if (reads == a) { if (undo) inIndex = true; else inTrash = true; }
                            if (reads == b) { if (undo) inTrash = false; else inIndex = false; }
                        }
                        IEnumerable<string> Index() { var r = inIndex ? new[] { tint } : []; Moved(); return r; }
                        IEnumerable<string> Trash() { var r = inTrash ? new[] { tint } : []; Moved(); return r; }
                        if (a == 0) { if (undo) inIndex = true; else inTrash = true; }
                        if (b == 0) { if (undo) inTrash = false; else inIndex = false; }
                        if (SceneFiles.Referenced(() => (0L, 0L), Index, Trash)?.Contains(tint) != true)
                            fails.Add($"a release loses a pick when {(undo ? "an Undo" : "a trash")} lands after its read {a} (first step) and {b} (second)");
                    }
            // more moves than that (an Undo, then a trash again, between the reads) can hide it from every read: a release
            // any trash or Undo overlapped deletes nothing (LibraryService.Moves), nor one that starts during one
            {
                bool inIndex = false, inTrash = true;
                int reads = 0;
                long started = 0, done = 0;
                void Moved()
                {
                    reads++;
                    if (reads == 1) { started++; inIndex = true; inTrash = false; done++; }
                    if (reads == 2) { started++; inTrash = true; inIndex = false; done++; }
                }
                IEnumerable<string> Index() { var r = inIndex ? new[] { tint } : []; Moved(); return r; }
                IEnumerable<string> Trash() { var r = inTrash ? new[] { tint } : []; Moved(); return r; }
                if (SceneFiles.Referenced(() => (started, done), Index, Trash) is { } kept && !kept.Contains(tint))
                    fails.Add("a release loses a pick when an Undo and then a trash again land between its reads");
                if (SceneFiles.Referenced(() => (1L, 0L), () => [], () => []) != null)
                    fails.Add("a release that starts while a trash or an Undo runs must delete nothing");
                IEnumerable<string> Unreadable() => throw new IOException("can't read");
                if (SceneFiles.Referenced(() => (0L, 0L), () => [], Unreadable) != null
                    || SceneFiles.Referenced(() => (0L, 0L), Unreadable, () => []) != null)
                    fails.Add("a release that can't read an index or the trash must delete nothing");
            }
        }
        catch (Exception e) { fails.Add($"scene file assertions threw {e.GetType().Name}: {e.Message}"); }
        finally
        {
            SceneFiles.TestRoot = was;
            try { Directory.Delete(root, true); } catch { }
        }
    }

    // ---- a preset's values layered over its base scene's properties (pure: WithPreset, PlayerMap over a list) -----------
    private static void PresetLayerAssertions(List<string> fails, List<SceneProp> scene)
    {
        static JsonElement J(string json) => JsonDocument.Parse(json).RootElement;
        static Dictionary<string, JsonElement> Vals(params (string Name, string Json)[] v) =>
            v.ToDictionary(x => x.Name, x => J(x.Json));
        string D(List<SceneProp> ps, string n) => ps.FirstOrDefault(p => p.Name == n)?.Default?.ToJsonString() ?? "missing";
        string SD(List<SceneProp> ps, string n) => ps.FirstOrDefault(p => p.Name == n)?.SceneDefault?.ToJsonString() ?? "missing";
        string Map(List<SceneProp> ps, Dictionary<string, JsonElement>? ov = null, Dictionary<string, JsonElement>? tr = null) =>
            JsonSerializer.Serialize(SceneProperties.PlayerMap(ps, ov, tr));
        string sceneBefore = string.Join(",", scene.Select(p => $"{p.Name}={p.Default?.ToJsonString()}"));

        // the preset's values become the defaults; the scene's own stay beside them
        var a = SceneProperties.WithPreset(scene, Vals(("schemecolor", "\"0 0 1\""), ("clock", "false")));
        if (D(a, "schemecolor") != "\"0 0 1\"" || SD(a, "schemecolor") != "\"0.5 0.25 1\"")
            fails.Add($"WithPreset schemecolor: default {D(a, "schemecolor")} scene default {SD(a, "schemecolor")}, want \"0 0 1\" / \"0.5 0.25 1\"");
        if (D(a, "clock") != "false" || SD(a, "clock") != "true")
            fails.Add($"WithPreset clock: default {D(a, "clock")} scene default {SD(a, "clock")}, want false / true");
        if (D(a, "name") != "\"YOURNAME\"" || SD(a, "name") != "\"YOURNAME\"")
            fails.Add($"WithPreset name (no preset value): default {D(a, "name")} scene default {SD(a, "name")}, want the scene's \"YOURNAME\" for both");
        if (string.Join(",", a.Select(p => p.Name)) != string.Join(",", scene.Select(p => p.Name)))
            fails.Add("WithPreset must keep the base's properties, in its order");
        if (string.Join(",", scene.Select(p => $"{p.Name}={p.Default?.ToJsonString()}")) != sceneBefore)
            fails.Add("WithPreset changed the base scene's own list (it is ForItem's cached copy, shared with the base's card)");
        if (scene.FirstOrDefault(p => p.Name == "schemecolor") is { } sc && sc.SceneDefault?.ToJsonString() != sc.Default?.ToJsonString())
            fails.Add("a plain scene's SceneDefault must be its Default");
        // its conditions see the preset's values: `style` shows only while `clock` is on
        if (SceneProperties.Visible(a.First(p => p.Name == "style").Condition, SceneProperties.Effective(a, null)))
            fails.Add("under the preset (clock false) `style` must be hidden");

        // values saved against an older base: a name it no longer has, a value its type refuses, a combo option gone, a
        // value of another JSON type (a number for a bool), WE's own settings — each dropped alone, the rest applied
        var b = SceneProperties.WithPreset(scene, Vals(("gone", "1"), ("clock", "\"notabool\""), ("style", "\"9\""),
            ("opacity", "0.5"), ("_d0", "null"), ("wec_brs", "50"), ("alignmentx", "50"), ("rate", "100")));
        if (D(b, "clock") != "true" || D(b, "style") != "\"2\"" || D(b, "opacity") != "0.5")
            fails.Add($"WithPreset stale values: clock {D(b, "clock")} style {D(b, "style")} opacity {D(b, "opacity")}, want true / \"2\" / 0.5");
        if (b.Any(p => p.Name is "gone" or "_d0" or "wec_brs" or "alignmentx" or "rate") || b.Count != scene.Count)
            fails.Add("WithPreset must never add a property the base doesn't define");
        // WE saves a bool as true/false or as 0/1; any other number for a bool means its type changed
        if (D(SceneProperties.WithPreset(scene, Vals(("clock", "0"))), "clock") != "false"
            || D(SceneProperties.WithPreset(scene, Vals(("clock", "1"))), "clock") != "true"
            || D(SceneProperties.WithPreset(scene, Vals(("opacity", "0.5"), ("clock", "0"))), "clock") != "false")
            fails.Add($"WithPreset: a bool saved as 0 / 1 must read as false / true (0 → {D(SceneProperties.WithPreset(scene, Vals(("clock", "0"))), "clock")})");
        if (D(SceneProperties.WithPreset(scene, Vals(("clock", "2"))), "clock") != "true"
            || D(SceneProperties.WithPreset(scene, Vals(("clock", "0.5"))), "clock") != "true")
            fails.Add("WithPreset: a number other than 0 / 1 for a bool property (its type changed) must be dropped");

        PresetImageAssertions(fails, scene);

        // a slider beyond its range is clamped like a user's value (64 is also the scene's default: 3 → 16 proves it applied)
        if (D(SceneProperties.WithPreset(scene, Vals(("bars", "999"))), "bars") != "64"
            || D(SceneProperties.WithPreset(scene, Vals(("bars", "3"))), "bars") != "16")
            fails.Add($"WithPreset bars 999 → {D(SceneProperties.WithPreset(scene, Vals(("bars", "999"))), "bars")}, 3 → "
                + $"{D(SceneProperties.WithPreset(scene, Vals(("bars", "3"))), "bars")}; want 64 and 16 (clamped)");

        // the player's map: scene defaults never sent → the preset's values → the card's tweaks → a drag's transient value
        var c = SceneProperties.WithPreset(scene, Vals(("schemecolor", "\"0 0 1\""), ("clock", "false"), ("opacity", "0.85")));
        void M(string what, string got, string want) { if (got != want) fails.Add($"PlayerMap {what} = {got}, want {want}"); }
        M("of a plain scene, no overrides", Map(scene), "{}");
        M("of a preset", Map(c), "{\"clock\":false,\"schemecolor\":[0,0,1]}"); // opacity = the scene's own: not sent
        M("of a preset + the card's tweak", Map(c, Vals(("clock", "true"))), "{\"clock\":true,\"schemecolor\":[0,0,1]}");
        M("of a preset + a tweak + a drag", Map(c, Vals(("clock", "true")), Vals(("schemecolor", "\"0 1 0\""))),
            "{\"clock\":true,\"schemecolor\":[0,1,0]}");
        M("of a preset + a refused tweak", Map(c, Vals(("clock", "\"maybe\""))), "{\"clock\":false,\"schemecolor\":[0,0,1]}");
    }

    // ---- a preset's own image for a scenetexture slot (`tex` in the test scene) -----------------------------------------
    private static void PresetImageAssertions(List<string> fails, List<SceneProp> scene)
    {
        static Dictionary<string, JsonElement> Tex(string json) => new() { ["tex"] = JsonDocument.Parse(json).RootElement };
        var root = Path.Combine("/tmp", "lpst-preset-" + Guid.NewGuid().ToString("N")[..8]);
        try
        {
            string dir = Path.Combine(root, "preset"), files = Path.Combine(dir, "files");
            Directory.CreateDirectory(files);
            File.WriteAllBytes(Path.Combine(files, "tint.png"), [0x89, (byte)'P', (byte)'N', (byte)'G']);
            File.WriteAllBytes(Path.Combine(files, "Anim.GIF"), [(byte)'G', (byte)'I', (byte)'F']);
            File.WriteAllText(Path.Combine(files, "notes.txt"), "not an image");
            File.WriteAllBytes(Path.Combine(root, "outside.png"), [0x89]);
            File.CreateSymbolicLink(Path.Combine(files, "out.png"), Path.Combine(root, "outside.png"));
            Directory.CreateDirectory(Path.Combine(files, "dir.png"));
            // a video where the base has an image slot (WE plays it there; the core streams it): the core's video
            // extensions in any case, the spaces and brackets of a Workshop file name
            File.WriteAllBytes(Path.Combine(files, "Intros [HD].mp4"), [0, 0, 0, 0x18]);
            File.WriteAllBytes(Path.Combine(files, "loop.WebM"), [0x1a, 0x45, 0xdf, 0xa3]);
            File.WriteAllBytes(Path.Combine(root, "outside.mp4"), [0]);
            File.CreateSymbolicLink(Path.Combine(files, "out.mp4"), Path.Combine(root, "outside.mp4"));
            // the preset folder reached through a link (a `local/<id>` link to Steam's folder): its files are still inside it
            var link = Path.Combine(root, "link");
            File.CreateSymbolicLink(link, dir);
            var real = Liascape.Web.ApiSecurity.RealPath(Path.Combine(files, "tint.png"))!;

            string? Default(string json, string? presetDir) =>
                SceneProperties.WithPreset(scene, Tex(json), presetDir).First(p => p.Name == "tex").Default?.GetValue<string>();
            string Map(string json, string? presetDir, Dictionary<string, JsonElement>? ov = null) =>
                JsonSerializer.Serialize(SceneProperties.PlayerMap(SceneProperties.WithPreset(scene, Tex(json), presetDir), ov));
            void Want(string what, string? got, string? want) { if (got != want) fails.Add($"preset image {what}: {got ?? "none"}, want {want ?? "none"}"); }

            Want("files/tint.png → its real path", Default("\"files/tint.png\"", dir), real);
            Want("through a linked preset folder", Default("\"files/tint.png\"", link), real);
            Want("a GIF (any case)", Default("\"files/Anim.GIF\"", dir), Liascape.Web.ApiSecurity.RealPath(Path.Combine(files, "Anim.GIF")));
            Want("PlayerMap sends it", Map("\"files/tint.png\"", dir), JsonSerializer.Serialize(new Dictionary<string, string> { ["tex"] = real }));
            var video = Liascape.Web.ApiSecurity.RealPath(Path.Combine(files, "Intros [HD].mp4"))!;
            Want("a video → its real path", Default("\"files/Intros [HD].mp4\"", dir), video);
            Want("a WebM (any case)", Default("\"files/loop.WebM\"", dir), Liascape.Web.ApiSecurity.RealPath(Path.Combine(files, "loop.WebM")));
            Want("PlayerMap sends the video", Map("\"files/Intros [HD].mp4\"", dir),
                JsonSerializer.Serialize(new Dictionary<string, string> { ["tex"] = video }));
            Want("a refused tweak of the slot keeps the preset's image", Map("\"files/tint.png\"", dir, Tex("\"/etc/passwd\"")),
                JsonSerializer.Serialize(new Dictionary<string, string> { ["tex"] = real }));
            foreach (var (json, why) in new[]
            {
                ("\"files/missing.png\"", "a missing file"), ("\"files/notes.txt\"", "not an image"), ("\"files/dir.png\"", "a folder"),
                ("\"../outside.png\"", "a path out of the folder"), ("\"files/../../outside.png\"", "a path through .."),
                ("\"files/out.png\"", "a link out of the folder"), ($"\"{Path.Combine(root, "outside.png")}\"", "an absolute path"),
                ("\"files/out.mp4\"", "a video linked out of the folder"), ("\"../outside.mp4\"", "a video out of the folder"),
                ("\"files/missing.mp4\"", "a missing video"),
                ("\"\"", "an empty value"), ("5", "a number"), ("\"files\\\\tint.png\"", "a backslash path"),
            })
            {
                Want(why + " is not sent (the base's own empty value stays)", Default(json, dir), "");
                Want(why + ": PlayerMap", Map(json, dir), "{}");
            }
            // why each is refused: the adapter logs it beside the preset and slot (`DroppedPresetImages`)
            foreach (var (json, want) in new[]
            {
                ("\"files/out.mp4\"", "outside the preset's folder"), ("\"../outside.mp4\"", "outside the preset's folder"),
                ("\"files/missing.mp4\"", "missing"), ("\"files/notes.txt\"", "not an image or a video"),
                ("\"files/dir.png\"", "not a file"), ("\"\"", null),
            })
            {
                SceneProperties.PresetImage(dir, JsonDocument.Parse(json).RootElement, out var why);
                Want($"why {json} is refused", why, want);
            }
            Want("without the preset's folder nothing resolves", Default("\"files/tint.png\"", null), "");
            Want("the base's own (empty) value is never sent", JsonSerializer.Serialize(SceneProperties.PlayerMap(scene, null)), "{}");
            // a scene's own default that happens to name an existing file (an absolute path written into a downloaded
            // project.json) is never sent: only an image WithPreset resolved inside a preset's folder goes to the core
            var own = scene.Select(p => p.Name == "tex" ? p with { Default = System.Text.Json.Nodes.JsonValue.Create(Path.Combine(root, "outside.png")) } : p).ToList();
            Want("a scene's own existing-file default is never sent", JsonSerializer.Serialize(SceneProperties.PlayerMap(own, null)), "{}");
            Want("…nor on a preset that leaves that slot alone",
                JsonSerializer.Serialize(SceneProperties.PlayerMap(SceneProperties.WithPreset(own, Tex("\"files/missing.png\""), dir), null)), "{}");
        }
        catch (Exception e) { fails.Add($"preset image assertions threw {e.GetType().Name}: {e.Message}"); }
        finally { try { Directory.Delete(root, true); } catch { } }
    }

    // A rotation passes over a watched folder's item whose file is away (LiascapePlayerProgram.PassOver), and only such a one:
    // one imported by hand or with its file there is as before. In a private library.
    private static void FileAwayAssertions(List<string> fails)
    {
        string tmp = Directory.CreateTempSubdirectory("liascape-selftest-away-").FullName;
        string? was = Environment.GetEnvironmentVariable("XDG_DATA_HOME");
        try
        {
            Environment.SetEnvironmentVariable("XDG_DATA_HOME", tmp);
            if (!LibraryStore.Root.StartsWith(tmp, StringComparison.Ordinal)) { fails.Add("file away: the library is not under the private data dir: not run"); return; }
            string dir = LibraryStore.SourceDir(LibraryStore.Imported), drive = Path.Combine(tmp, "drive");
            Directory.CreateDirectory(drive);
            string Linked(string key)
            {
                File.WriteAllText(Path.Combine(drive, key + ".mp4"), "x");
                Directory.CreateDirectory(Path.Combine(dir, key));
                var link = Path.Combine(dir, key, key + ".mp4");
                File.CreateSymbolicLink(link, Path.Combine(drive, key + ".mp4"));
                return link;
            }
            string here = Linked("here"), gone = Linked("gone"), byHand = Linked("hand");
            File.WriteAllText(Path.Combine(dir, "index.json"), "{\"here\":{\"watchedFrom\":\"/w\"},\"gone\":{\"watchedFrom\":\"/w\"},\"hand\":{}}");
            File.Delete(Path.Combine(drive, "gone.mp4")); File.Delete(Path.Combine(drive, "hand.mp4"));
            string Skips(params string[] paths) => string.Join(" ", LiascapePlayerProgram.PassOver(
                paths.Select(p => new LiascapePlayerProgram.Item(p, [], false)).ToList(), PlayerHelper.FileAway).Select(i => i.Skip));
            if (Skips(here, gone, byHand) is var got && got != "False True False") fails.Add($"file away: skips {got}, want only the watched folder's missing one");
            if (Skips(gone) is var alone && alone != "False") fails.Add("file away: with nothing else to play it must not be skipped");
        }
        finally
        {
            Environment.SetEnvironmentVariable("XDG_DATA_HOME", was);
            try { Directory.Delete(tmp, recursive: true); } catch { }
        }
    }

    // ---- next/prev/random's scene-skip decision point -----------------------------------------
    // StepLibrary/ApplyRandom (PlayerHelper) skip a path exactly when
    // `IsScenePath(path) && !PlayerStatus.ScenesPlayable(settings)` — the same formula the
    // private IsSkippedPath uses, reused here rather than invented (player-adapter.md § Scenes and loudness). Needs no
    // player and no `serve` — pure decision logic.
    private static void SceneSkipAssertions(List<string> fails)
    {
        const string scenePath = "/tmp/liascape-selftest-lib/workshop/123";   // no extension → a scene
        const string videoPath = "/tmp/liascape-selftest-lib/imported/v1/v1.mp4";

        if (!PlayerHelper.IsScenePath(scenePath)) fails.Add("IsScenePath(workshop dir) should be true");
        if (PlayerHelper.IsScenePath(videoPath)) fails.Add("IsScenePath(.mp4) should be false");

        static bool WouldSkip(string path, AppSettings s) =>
            PlayerHelper.IsScenePath(path) && !PlayerStatus.ScenesPlayable(s);

        // liascape-player: playable exactly when the player has the `scene` capability — the
        // capability half is SceneAdapterAssertions' truth table (pure: asking the shared client
        // here would greet whatever player owns the default socket)
        static bool LiascapeSkip(string path, bool cap) =>
            PlayerHelper.IsScenePath(path) && !PlayerStatus.ScenesPlayableFor(true, () => cap);
        if (!LiascapeSkip(scenePath, cap: false)) fails.Add("liascape-player without the scene capability should skip a scene");
        if (LiascapeSkip(scenePath, cap: true)) fails.Add("liascape-player with the scene capability + AllowScenes should play a scene");
        if (LiascapeSkip(videoPath, cap: false)) fails.Add("liascape-player should never skip a video");

        var scenesOff = new AppSettings { AllowScenes = false };
        if (!WouldSkip(scenePath, scenesOff))
            fails.Add("AllowScenes=false should skip a scene");

        // a preset that can't play (here: its file names no base) is skipped by every picker and refused by Apply with
        // its reason, scenes playable or not; a plain scene folder beside it is not
        var root = Path.Combine("/tmp", "lpst-preset-skip-" + Guid.NewGuid().ToString("N")[..8]);
        try
        {
            string noBase = Path.Combine(root, "910000201"), plain = Path.Combine(root, "900000001");
            Directory.CreateDirectory(noBase); Directory.CreateDirectory(plain);
            File.WriteAllText(Path.Combine(noBase, "project.json"), "{\"preset\":{\"color\":\"0 0 1\"},\"title\":\"No base\"}");
            File.WriteAllText(Path.Combine(plain, "project.json"), "{\"type\":\"scene\",\"file\":\"scene.json\"}");
            if (PlayerHelper.PresetUnplayableReason(noBase) != Presets.NoBaseReason)
                fails.Add($"PresetUnplayableReason(a preset naming no base) = {PlayerHelper.PresetUnplayableReason(noBase) ?? "null"}, want \"{Presets.NoBaseReason}\"");
            if (!PlayerHelper.SkippedForRotation(noBase, scenesPlayable: true)) fails.Add("a preset that can't play must be skipped by the pickers (scenes playable)");
            if (PlayerHelper.PresetUnplayableReason(plain) != null) fails.Add("PresetUnplayableReason(a plain scene) must be null");
            if (PlayerHelper.SkippedForRotation(plain, scenesPlayable: true)) fails.Add("a plain scene (playable, not crashed) must not be skipped");
        }
        finally { try { Directory.Delete(root, true); } catch { } }
    }

    // ---- presets: a preset's status (pure: StatusFor's table) and reading its project.json (Presets.Read) ---------------
    private static void PresetAssertions(List<string> fails)
    {
        static PresetFile F(string? baseId) =>
            new(baseId, new Dictionary<string, JsonElement> { ["color"] = JsonDocument.Parse("\"0 0 1\"").RootElement });
        const string baseDir = "/lib/workshop/123";
        void Row(string what, PresetFile f, string? selfId, string? baseKind, string? dir, string? kind,
            PresetProblem want, string? wantDir, string? wantReason)
        {
            var got = Presets.StatusFor(f, selfId, baseKind, id => id == f.BaseId ? dir : null, d => d == dir ? kind : null);
            if (got.Problem != want || got.BaseDir != wantDir || got.Reason != wantReason)
                fails.Add($"preset status ({what}) = {got.Problem} {got.BaseDir ?? "null"} \"{got.Reason}\", want {want} {wantDir ?? "null"} \"{wantReason}\"");
        }
        Row("base found, a scene", F("123"), "910", null, baseDir, "scene", PresetProblem.None, baseDir, null);
        Row("no base id", F(null), "910", null, baseDir, "scene", PresetProblem.NoBase, null, "Its preset file names no base scene");
        Row("its own id", F("910"), "910", null, "/lib/workshop/910", "preset", PresetProblem.NoBase, null, "Its preset file names no base scene");
        Row("the download said web, no base here", F("123"), "910", "web", null, null, PresetProblem.BaseNotScene, null, "Its base is a web wallpaper, not a scene");
        Row("the download said web, a video base here", F("123"), "910", "web", baseDir, "video", PresetProblem.BaseNotScene, null, "Its base is a web wallpaper, not a scene");
        Row("the download said web, a scene base here now", F("123"), "910", "web", baseDir, "scene", PresetProblem.None, baseDir, null);
        Row("the download said scene", F("123"), "910", "scene", baseDir, "scene", PresetProblem.None, baseDir, null);
        Row("no base folder", F("123"), "910", null, null, null, PresetProblem.NeedsBase, null, "Needs its base scene");
        Row("a base folder of no kind (not whole yet)", F("123"), "910", null, baseDir, null, PresetProblem.NeedsBase, null, "Needs its base scene");
        Row("the base is a preset", F("123"), "910", null, baseDir, "preset", PresetProblem.BaseNotScene, baseDir, "Its base is a preset wallpaper, not a scene");
        Row("the base is a video", F("123"), "910", null, baseDir, "video", PresetProblem.BaseNotScene, baseDir, "Its base is a video wallpaper, not a scene");
        Row("the download said application", F("123"), "910", "application", null, null, PresetProblem.BaseNotScene, null, "Its base is an application wallpaper, not a scene");

        // Read over Wallpaper Engine's own files (scripts/test-fixtures/presets/<id>/project.json, from real Workshop items)
        string? fx = null;
        foreach (var start in new[] { Environment.CurrentDirectory, AppContext.BaseDirectory })
            for (var d = new DirectoryInfo(start); d != null && fx == null; d = d.Parent)
                if (Directory.Exists(Path.Combine(d.FullName, "scripts/test-fixtures/presets"))) fx = Path.Combine(d.FullName, "scripts/test-fixtures/presets");
        var dirs = fx == null ? [] : Directory.GetDirectories(fx);
        if (dirs.Length == 0) fails.Add("preset fixtures not found (scripts/test-fixtures/presets: run the self-test from the checkout)");
        foreach (var d in dirs)
        {
            var f = Presets.Read(d);
            if (f == null) { fails.Add($"Presets.Read({Path.GetFileName(d)}) = null, want a preset"); continue; }
            if (f.BaseId is not { Length: > 0 } b || !b.All(char.IsAsciiDigit) || f.Values.Count == 0)
                fails.Add($"Presets.Read({Path.GetFileName(d)}): base {f.BaseId ?? "null"}, {f.Values.Count} values; want a digit id and its values");
        }
        var tmp = Directory.CreateTempSubdirectory("liascape-selftest-presets-").FullName;
        try
        {
            string Dir(string name, string pj) { var d = Path.Combine(tmp, name); Directory.CreateDirectory(d); File.WriteAllText(Path.Combine(d, "project.json"), pj); return d; }
            if (Presets.Read(Dir("scene", "{\"type\":\"scene\",\"file\":\"scene.json\",\"general\":{\"properties\":{}}}")) != null)
                fails.Add("Presets.Read(a scene's project.json) should be null");
            if (Presets.Read(Dir("typed", "{\"type\":\"scene\",\"preset\":{\"a\":1},\"dependency\":\"123\"}")) != null)
                fails.Add("Presets.Read(a project.json with a type) should be null: a preset has none");
            if (Presets.Read(Dir("bad", "{\"preset\":{\"a\":1},\"dependency\":\"12")) != null)
                fails.Add("Presets.Read(malformed JSON) should be null");
            if (Presets.Read(Path.Combine(tmp, "none")) != null) fails.Add("Presets.Read(no folder) should be null");
            if (Presets.Read(Dir("nodep", "{\"preset\":{\"a\":1},\"title\":\"x\"}")) is not { BaseId: null })
                fails.Add("Presets.Read(a preset without a dependency) should be a preset with no base id (greyed with its reason)");
            if (Presets.Read(Dir("pathdep", "{\"preset\":{\"a\":1},\"dependency\":\"../123\"}")) is not { BaseId: null })
                fails.Add("Presets.Read(a non-digit dependency) should be a preset with no base id");
            // the cache follows the file: rewritten (another size) → read again
            var c = Dir("cached", "{\"preset\":{\"a\":1},\"dependency\":\"5\"}");
            Presets.Read(c);
            File.WriteAllText(Path.Combine(c, "project.json"), "{\"preset\":{\"a\":1,\"b\":2},\"dependency\":\"777\"}");
            if (Presets.Read(c) is not { BaseId: "777", Values.Count: 2 }) fails.Add("Presets.Read must read a changed project.json again (cached by mtime + size)");
        }
        finally { try { Directory.Delete(tmp, true); } catch { } }
    }

    // ---- item 6: queue depth cap, never blocks a caller --------------------------------------
    // Needs no player at all — LiascapePlayerMedia.Queue is pure in-process chaining. One slow item clogs
    // the single-worker FIFO deterministically (no timing race needed to "win" against the drain), so
    // a burst enqueued right behind it piles up — the cap must bound it, and enqueueing itself must
    // never block regardless of how clogged the chain is.
    // The card's VRAM total learned while a settings edit lands: what the player's guard ends on is the newest saved
    // settings bounded by the total, whatever order the two reach the queue in. The settings read here hands over the
    // snapshot it read and saves a disable right after (the edit a learner holding that snapshot must not overwrite).
    private static void VramCapRaceAssertions(List<string> fails)
    {
        // a set queued by a running one lands after Drain's mark: drain until nothing is left
        static void DrainAll() { for (int i = 0; i < 10 && LiascapePlayerMedia.QueueDepth > 0; i++) try { LiascapePlayerMedia.Drain().Wait(5000); } catch { } }
        var keep = PlayerStatus.VramTotalForTest;
        var sent = new List<double>();
        LiascapePlayerMedia.TestPlayerProp = (p, v) => { if (p == "scene_vram_limit_mib") lock (sent) sent.Add(Convert.ToDouble(v)); };
        try
        {
            using var h = JsonDocument.Parse("""{"vram":{"ok":true,"reason":null,"probe":"fake","total_mib":8192}}""");
            var on = new AppSettings { LimitVramPerScene = true, SceneVramLimitMib = 20000 };
            var off = new AppSettings { LimitVramPerScene = false, SceneVramLimitMib = 20000 };
            // a disable saved after the learner read the settings, before its set was queued
            PlayerStatus.VramTotalForTest = null;
            var saved = on; bool raced = false;
            _ = LiascapePlayerMedia.Queue(() => { Thread.Sleep(200); return 0; }); // clog: both sets wait their turn
            PlayerStatus.NoteVramTotal(h.RootElement, () =>
            {
                var read = saved;
                if (!raced) { raced = true; saved = off; LiascapePlayerMedia.ApplyGpuSettings(on, off); }
                return read;
            });
            DrainAll();
            lock (sent)
                if (sent.Count == 0 || sent[^1] != 0) fails.Add($"the VRAM total learned while the cap was turned off: the guard ended on {(sent.Count == 0 ? "nothing" : sent[^1])} ([{string.Join(", ", sent)}]), want 0 (off, the newer edit)");
            // learned with the cap on and no edit: the guard gets the card's total
            PlayerStatus.VramTotalForTest = null; lock (sent) sent.Clear();
            PlayerStatus.NoteVramTotal(h.RootElement, () => on);
            DrainAll();
            lock (sent)
                if (sent.Count == 0 || sent[^1] != 8192) fails.Add($"the VRAM total learned with a 20000 MiB cap on: the guard ended on {(sent.Count == 0 ? "nothing" : sent[^1])}, want 8192");
        }
        finally { LiascapePlayerMedia.TestPlayerProp = null; PlayerStatus.VramTotalForTest = keep; }
    }

    // A new player's health before its VRAM sample is in (`vram.ok` null): the total is asked for again until it comes, and
    // the playing wallpaper's guard then gets the bound; no measurement (`ok: false`) is asked once; a sample that never
    // comes stops after the tries.
    private static void VramLearnAssertions(List<string> fails)
    {
        var keep = PlayerStatus.VramTotalForTest;
        var sent = new List<double>();
        LiascapePlayerMedia.TestPlayerProp = (p, v) => { if (p == "scene_vram_limit_mib") lock (sent) sent.Add(Convert.ToDouble(v)); };
        const string Pending = """{"vram":{"ok":null,"reason":null,"pending":true}}""";
        const string Known = """{"vram":{"ok":true,"reason":null,"probe":"fake","total_mib":8192}}""";
        const string None = """{"vram":{"ok":false,"reason":"no VRAM measurement here","probe":"none","total_mib":null}}""";
        var on = new AppSettings { LimitVramPerScene = true, SceneVramLimitMib = 20000 };
        (int? total, int asked, double? last) Learn(params string[] answers)
        {
            PlayerStatus.VramTotalForTest = null; lock (sent) sent.Clear();
            int asked = 0;
            JsonElement? H() { var a = answers[Math.Min(asked, answers.Length - 1)]; asked++; return JsonDocument.Parse(a).RootElement.Clone(); }
            LiascapePlayerMedia.LearnVramTotal(H, LiascapePlayerMedia.VramLearnTries, next => next(), () => on);
            for (int i = 0; i < 10 && LiascapePlayerMedia.QueueDepth > 0; i++) try { LiascapePlayerMedia.Drain().Wait(5000); } catch { }
            lock (sent) return (PlayerStatus.VramTotalMib, asked, sent.Count == 0 ? null : sent[^1]);
        }
        try
        {
            var a = Learn(Pending, Pending, Known);
            if (a != (8192, 3, 8192)) fails.Add($"a new player's VRAM sample still running, then 8192: total {a.total}, asked {a.asked}, the guard {a.last}; want 8192, 3, 8192 (asked again until the total came)");
            var b = Learn(None);
            if (b != (null, 1, null)) fails.Add($"no VRAM measurement: total {b.total}, asked {b.asked}, the guard {b.last}; want unknown, asked once, nothing sent");
            var c = Learn(Pending);
            if (c != (null, LiascapePlayerMedia.VramLearnTries, null)) fails.Add($"a VRAM sample that never comes: total {c.total}, asked {c.asked}, want unknown after {LiascapePlayerMedia.VramLearnTries} tries");
        }
        finally { LiascapePlayerMedia.TestPlayerProp = null; PlayerStatus.VramTotalForTest = keep; }
    }

    // ---- a pause toggle that waits in the queue: every page hears the value the player took, in that order ----------------
    private static void PauseToggleAssertions(List<string> fails)
    {
        var tmp = Directory.CreateTempSubdirectory("lsp-pause-").FullName;
        var told = new System.Collections.Concurrent.ConcurrentQueue<string>();
        bool paused = false;
        using var fake = new ScriptedPlayer(Path.Combine(tmp, "p.sock"));
        fake.Result = cmd =>
        {
            if (cmd == "set" && fake.Asked.Last().Args is var sent && sent.Contains("player.paused")) paused = sent.Contains("true");
            return cmd switch { "hello" => "{\"pid\":1,\"capabilities\":[]}", "get" => $"{{\"value\":{(paused ? "true" : "false")}}}", _ => "{}" };
        };
        try
        {
            LiascapePlayerClient.Shared = new LiascapePlayerClient(fake.Path) { AutoSpawn = false };
            LiascapePlayerClient.Shared.Call("hello", null, 5000);
            Liascape.Web.EventBus.Tap = (type, json) => { if (type == "pause-changed") told.Enqueue(json.Contains("\"paused\":true") ? "paused" : "playing"); };
            _ = LiascapePlayerMedia.Queue(() => Thread.Sleep(300)); // a switch the toggles wait behind
            foreach (var press in new[] { "first", "second", "third" })
                if (Liascape.Web.AppOps.RunAction("toggle-pause") is string why) fails.Add($"pause toggle: the {press} press → {why}");
            if (!LiascapePlayerMedia.Drain().Wait(8000)) fails.Add("pause toggle: the queue never drained");
            var sets = fake.Asked.Count(a => a.Cmd == "set" && a.Args.Contains("player.paused"));
            if (sets != 3 || !paused) fails.Add($"pause toggle: three presses set the pause {sets} times and left it {(paused ? "on" : "off")}, want 3 and on");
            if (!told.SequenceEqual(["paused", "playing", "paused"])) fails.Add($"pause toggle: the pages heard {string.Join(", ", told)}, want paused, playing, paused");
        }
        finally
        {
            Liascape.Web.EventBus.Tap = null;
            LiascapePlayerClient.ResetShared();
            try { Directory.Delete(tmp, true); } catch { }
        }
    }

    // ---- the backend's own auto-mute (AudioMonitor, for a player that can't hear other apps) over stand-in sound tools: `streams`
    // is what `pactl list sink-inputs` says, a `pactl subscribe` leaves its pid in `subscribed` and ends when that is killed (the
    // sound server going), every parec leaves a line in `heard` and hears a stream at full level ---------------------------------
    private static void AudioMonitorAssertions(List<string> fails)
    {
        var dir = Directory.CreateTempSubdirectory("lsp-mon-").FullName;
        var pathWas = Environment.GetEnvironmentVariable("PATH");
        string At(string name) => Path.Combine(dir, name);
        void Tool(string name, string body)
        {
            File.WriteAllText(At(name), $"#!/bin/sh\nd='{dir}'\n{body}\n");
            File.SetUnixFileMode(At(name), UnixFileMode.UserRead | UnixFileMode.UserWrite | UnixFileMode.UserExecute);
        }
        string[] Lines(string name) => File.Exists(At(name)) ? File.ReadAllLines(At(name)) : [];
        bool Until(Func<bool> done, int ms)
        {
            for (var sw = Stopwatch.StartNew(); sw.ElapsedMilliseconds < ms; Thread.Sleep(20)) if (done()) return true;
            return done();
        }
        // that many other apps play from now on (a watch that runs already isn't told)
        void Playing(int n) => File.WriteAllText(At("streams"), string.Concat(Enumerable.Range(1, n).Select(i => $"Sink Input #{i}\n\tDriver: test\n")));
        try
        {
            Tool("pactl", """
                case "$1 $2" in
                  "subscribe "*) echo $$ >> "$d/subscribed"; exec sleep 600 ;;
                  "list sink-inputs") cat "$d/streams" ;;
                esac
                """);
            Tool("parec", """
                echo $$ >> "$d/heard"
                while cat "$d/loud"; do sleep 0.02; done
                """);
            // two media players, the first one paused; it answers for the first alone unless asked for all
            Tool("playerctl", """
                case " $* " in
                  *" -a "*) printf 'Paused\nPlaying\n' ;;
                  *) echo Paused ;;
                esac
                """);
            File.WriteAllBytes(At("loud"), Enumerable.Range(0, 160).SelectMany(_ => BitConverter.GetBytes(1f)).ToArray());
            Environment.SetEnvironmentVariable("PATH", dir + ":" + pathWas);

            // the sound server restarts: an app that plays on the new one still mutes
            Playing(0);
            AudioMonitor.Start(20, 20, -70);
            if (!Until(() => Lines("subscribed").Length == 1, 5000)) fails.Add("auto-mute over a sound server restart: the first server was never watched, proved nothing");
            else
            {
                Playing(1);
                kill(int.Parse(Lines("subscribed")[0]), 15);
                if (!Until(() => AudioMonitor.IsMuted, 8000)) fails.Add($"auto-mute over a sound server restart: an app on the new server never mutes (servers watched: {Lines("subscribed").Length}, want 2)");
            }
            AudioMonitor.Stop();

            // an auto-mute setting changed while apps play: the run before it ends a moment later and takes nothing from this one's count
            for (int round = 0; round < 5; round++)
            {
                Playing(8);
                File.Delete(At("heard"));
                AudioMonitor.Start(60_000, 20, -70);
                if (!Until(() => Lines("heard").Length >= 8, 5000)) { fails.Add($"auto-mute over a setting change: {Lines("heard").Length} of 8 apps heard, proved nothing"); break; }
                Thread.Sleep(200); // each one's level read
                Playing(1);
                AudioMonitor.Start(20, 20, -70);
                bool muted = Until(() => AudioMonitor.IsMuted, 3000);
                AudioMonitor.Stop();
                if (!muted) { fails.Add($"auto-mute over a setting change: the app that plays never mutes (round {round + 1} of 5)"); break; }
            }

            // "Only mute for media players": the second of two players plays
            Playing(1);
            AudioMonitor.Start(20, 20, -70, onlyIfMprisActive: true);
            if (!Until(() => AudioMonitor.IsMuted, 5000)) fails.Add("auto-mute for media players only: a player that plays beside a paused one never mutes");
        }
        finally
        {
            AudioMonitor.Stop();
            Environment.SetEnvironmentVariable("PATH", pathWas);
            try { Directory.Delete(dir, true); } catch { }
        }
    }

    private static void QueueDepthAssertions(List<string> fails)
    {
        _ = LiascapePlayerMedia.Queue(() => { Thread.Sleep(1500); return 0; });
        var sw = Stopwatch.StartNew();
        for (int i = 0; i < LiascapePlayerMedia.MaxQueueDepth + 60; i++) LiascapePlayerMedia.Queue(() => 0);
        sw.Stop();
        if (sw.ElapsedMilliseconds > 500) fails.Add($"enqueueing behind a clogged queue took {sw.ElapsedMilliseconds} ms (must never block the caller)");
        if (LiascapePlayerMedia.QueueDepth > LiascapePlayerMedia.MaxQueueDepth) fails.Add($"queue depth {LiascapePlayerMedia.QueueDepth} exceeds the cap {LiascapePlayerMedia.MaxQueueDepth}");
        try { LiascapePlayerMedia.Drain().Wait(8000); } catch { }
        if (LiascapePlayerMedia.QueueDepth != 0) fails.Add($"queue depth {LiascapePlayerMedia.QueueDepth} after draining, want 0");

        // Coalescing (speed storm): the newest command of a key replaces a still-pending one, the rest
        // keep their order, and nothing coalesces across an essential command (a switch/stop barrier).
        var ran = new List<string>();
        void Rec(string s) { lock (ran) ran.Add(s); }
        _ = LiascapePlayerMedia.Queue(() => { Thread.Sleep(300); return 0; }); // clog: everything below piles up
        var a1 = LiascapePlayerMedia.QueueSet("t:a", () => Rec("a1"));
        LiascapePlayerMedia.QueueSet("t:b", () => Rec("b1"));
        LiascapePlayerMedia.QueueSet("t:a", () => Rec("a2"));   // replaces a1; b1 keeps its place before it
        LiascapePlayerMedia.QueueEssential(() => Rec("E1"));    // barrier
        LiascapePlayerMedia.QueueSet("t:a", () => Rec("a3"));   // after the barrier: never merged into a2
        LiascapePlayerMedia.QueueSet("t:a", () => Rec("a4"));   // replaces a3
        try { LiascapePlayerMedia.Drain().Wait(5000); } catch { }
        var want = "b1 a2 E1 a4";
        lock (ran) if (string.Join(" ", ran) != want) fails.Add($"coalescing order: ran `{string.Join(" ", ran)}`, want `{want}`");
        if (!a1.IsCompleted) fails.Add("a replaced command's task didn't complete with its replacement");

        // At the cap: a set whose key is pending still lands (the newest value, not dropped), an
        // essential command is admitted anyway, and a NEW key that can't coalesce is refused.
        ran.Clear();
        _ = LiascapePlayerMedia.Queue(() => { Thread.Sleep(600); return 0; });
        LiascapePlayerMedia.QueueSet("t:c", () => Rec("c1"));
        for (int i = 0; i < LiascapePlayerMedia.MaxQueueDepth + 20; i++) { int k = i; LiascapePlayerMedia.QueueSet($"t:d{k}", () => Rec("d")); }
        int atCap = LiascapePlayerMedia.QueueDepth;
        LiascapePlayerMedia.QueueSet("t:c", () => Rec("c2"));
        LiascapePlayerMedia.QueueSet("t:new", () => Rec("new"));
        LiascapePlayerMedia.QueueEssential(() => Rec("E2"));
        try { LiascapePlayerMedia.Drain().Wait(8000); } catch { }
        lock (ran)
        {
            if (atCap != LiascapePlayerMedia.MaxQueueDepth) fails.Add($"distinct keys past the cap: depth {atCap}, want {LiascapePlayerMedia.MaxQueueDepth}");
            if (ran.Contains("c1") || !ran.Contains("c2")) fails.Add($"at the cap the newest set of a pending key must replace it (c1 ran {ran.Contains("c1")}, c2 ran {ran.Contains("c2")})");
            if (ran.Contains("new")) fails.Add("at the cap a new key that can't coalesce was admitted");
            if (ran.LastOrDefault() != "E2") fails.Add($"an essential command at the cap didn't run last (last: {ran.LastOrDefault() ?? "none"})");
        }
        if (LiascapePlayerMedia.QueueDepth != 0) fails.Add($"queue depth {LiascapePlayerMedia.QueueDepth} after the coalescing checks, want 0");
        // the cap logs what filled it (a bare "dropping a queued command" can't tell which)
        if (LiascapePlayerMedia.CapDrops < 1 || LiascapePlayerMedia.LastCapHistogram is not { } hist || !hist.Contains("t:d"))
            fails.Add($"at the cap: drops {LiascapePlayerMedia.CapDrops}, histogram `{LiascapePlayerMedia.LastCapHistogram ?? "none"}` (want the pending kinds)");

        // A batch (per-item passes — /library/speed of every item): members join the pending batch of their key,
        // each once, at the tail; never across a barrier.
        ran.Clear();
        _ = LiascapePlayerMedia.Queue(() => { Thread.Sleep(300); return 0; });
        var x1 = LiascapePlayerMedia.QueueBatch("t:batch", "/x", m => Rec("B[" + string.Join(",", m.Order(StringComparer.Ordinal)) + "]"));
        LiascapePlayerMedia.QueueSet("t:e", () => Rec("e1"));
        for (int i = 0; i < LiascapePlayerMedia.MaxQueueDepth + 20; i++)
            LiascapePlayerMedia.QueueBatch("t:batch", i % 2 == 0 ? "/y" : "/x", m => Rec("B[" + string.Join(",", m.Order(StringComparer.Ordinal)) + "]"));
        int batchDepth = LiascapePlayerMedia.QueueDepth;
        LiascapePlayerMedia.QueueEssential(() => Rec("E3"));
        LiascapePlayerMedia.QueueBatch("t:batch", "/z", m => Rec("B[" + string.Join(",", m.Order(StringComparer.Ordinal)) + "]"));
        try { LiascapePlayerMedia.Drain().Wait(5000); } catch { }
        want = "e1 B[/x,/y] E3 B[/z]";
        lock (ran) if (string.Join(" ", ran) != want) fails.Add($"batch order: ran `{string.Join(" ", ran)}`, want `{want}`");
        if (batchDepth > 3) fails.Add($"a batch burst queued {batchDepth} commands, want the clog + e1 + one batch");
        if (!x1.IsCompleted) fails.Add("a merged batch's first task didn't complete");
    }

    // ---- protocol round-trip -----------------------------------------------------------------
    private static void RoundTrip(List<string> fails)
    {
        var bin = PlayerStatus.ResolveBinary();
        if (bin == null) { fails.Add("liascape-player binary not found (set LIASCAPE_PLAYER_BIN)"); return; }
        var tmp = Path.Combine("/tmp", "lpst-" + Guid.NewGuid().ToString("N")[..8]); // socket path < 108 bytes
        Directory.CreateDirectory(Path.Combine(tmp, "rt"));
        Directory.CreateDirectory(Path.Combine(tmp, "st"));
        var sock = Path.Combine(tmp, "rt", "player.sock");
        Process? serve = null;
        try
        {
            string a = Path.Combine(tmp, "a.mp4"), b = Path.Combine(tmp, "b.mp4");
            if (!Clip(a, "testsrc2") || !Clip(b, "smptebars")) { fails.Add("ffmpeg could not make the test clips"); return; }

            var psi = new ProcessStartInfo(bin) { UseShellExecute = false, RedirectStandardOutput = true, RedirectStandardError = true };
            foreach (var x in new[] { "serve", "--headless", "--outputs", "640x360@60", "--clock", "stepped", "--ao", "null", "--socket", sock })
                psi.ArgumentList.Add(x);
            psi.Environment["XDG_RUNTIME_DIR"] = Path.Combine(tmp, "rt");
            psi.Environment["XDG_STATE_HOME"] = Path.Combine(tmp, "st");
            psi.Environment.Remove("LIASCAPE_PLAYER_SOCKET");
            psi.Environment.Remove("LD_LIBRARY_PATH"); // a stray one on this machine breaks the Nix binary's libs
            psi.Environment["LIASCAPE_PLAYER_ALLOW_SYNTHETIC_SCENES"] = "1"; // the scene round trip below (a synthetic scene)
            if (TransitionService.ResolveDir() is { } tdir) psi.Environment["LIASCAPE_TRANSITIONS_DIR"] = tdir;
            var logPath = Path.Combine(tmp, "serve.log");
            serve = Process.Start(psi)!;
            serve.OutputDataReceived += (_, e) => { if (e.Data != null) try { File.AppendAllText(logPath, e.Data + "\n"); } catch { } };
            serve.ErrorDataReceived += (_, e) => { if (e.Data != null) try { File.AppendAllText(logPath, e.Data + "\n"); } catch { } };
            serve.BeginOutputReadLine(); serve.BeginErrorReadLine();

            var client = new LiascapePlayerClient(sock) { AutoSpawn = false };
            LiascapePlayerClient.Shared = client; // LiascapePlayerMedia talks to the private server only
            if (!client.WaitForSocket(5000)) { fails.Add($"headless serve never opened its socket (exit={(serve.HasExited ? serve.ExitCode : -1)})"); return; }

            // `serve` is the SUPERVISOR we spawned (serve forks+execs the compositor before anything else
            // runs) — hello.pid is the compositor CHILD, a different pid; hello.supervisor_pid is serve.Id.
            var hello = client.Call("hello", null);
            if (hello.GetProperty("protocol").GetInt32() != 1) fails.Add("hello: protocol != 1");
            int helloPid = hello.GetProperty("pid").GetInt32();
            int? helloSup = hello.TryGetProperty("supervisor_pid", out var supEl) && supEl.ValueKind == JsonValueKind.Number ? supEl.GetInt32() : (int?)null;
            if (helloPid == serve.Id) fails.Add("hello: pid equals the spawned supervisor pid — expected the compositor child's own pid");
            if (helloSup != serve.Id) fails.Add($"hello: supervisor_pid {helloSup?.ToString() ?? "null"} != spawned supervisor {serve.Id}");
            if (client.PlayerPid != helloPid) fails.Add($"client.PlayerPid {client.PlayerPid} != hello.pid {helloPid}");
            if (client.SupervisorPid != helloSup) fails.Add($"client.SupervisorPid {client.SupervisorPid} != hello.supervisor_pid {helloSup}");
            // the capabilities `hello` lists (this private player allows synthetic scenes, so it
            // has `scene` whenever liascape-scene-worker resolves — next to liascape-player in the dev tree)
            var caps = hello.GetProperty("capabilities").EnumerateArray().Select(x => x.GetString()).ToHashSet();
            if (!client.Capabilities.Contains("video")) fails.Add($"client.Capabilities = [{string.Join(",", client.Capabilities)}], want hello's [{string.Join(",", caps)}]");
            if (!caps.Contains("scene")) fails.Add($"the private player (synthetic scenes allowed) has no `scene` capability [{string.Join(",", caps)}] — is liascape-scene-worker built next to {bin}?");
            if (client.ScenesAvailable != caps.Contains("scene")) fails.Add($"client.ScenesAvailable = {client.ScenesAvailable}, hello says scene={caps.Contains("scene")}");

            // the stepped clock only moves on `step` → a pump on its own connection (pausable)
            var stepper = new LiascapePlayerClient(sock) { AutoSpawn = false };
            var stepping = new ManualResetEventSlim(true);
            using var stop = new CancellationTokenSource();
            var pump = Task.Run(() =>
            {
                while (!stop.IsCancellationRequested)
                {
                    stepping.Wait(stop.Token);
                    try { stepper.Call("step", new Dictionary<string, object?> { ["ms"] = 40 }, 10000); }
                    catch (Exception e) when (!stop.IsCancellationRequested) { Thread.Sleep(20); _ = e; }
                }
            });
            var sw = Stopwatch.StartNew();
            void Phase(string what) { Console.Error.WriteLine($"  selftest {sw.ElapsedMilliseconds,6} ms  {what}"); }
            try
            {
                var s = new AppSettings { NoAudio = false, Volume = 100 };
                int outcomes0 = LiascapePlayerMedia.EventOutcomes; // the fake players' own

                // A = colour (no previous picture), align now
                var red = client.Call("transition", new Dictionary<string, object?>
                {
                    ["outputs"] = "out:*",
                    ["to"] = new Dictionary<string, object?> { ["kind"] = "color", ["color"] = new[] { 1.0, 0.0, 0.0 } },
                });
                var redCorr = red.GetProperty("corr").GetString()!;
                var redOut = LiascapePlayerMedia.WaitCorr(redCorr, CancellationToken.None, 10000).GetAwaiter().GetResult();
                Phase("colour handoff");
                if (redOut != "handoff") { fails.Add($"colour transition {redCorr}: {redOut}"); return; }

                if (LiascapePlayerMedia.EventOutcomes != outcomes0) fails.Add("an outcome arrived as an event before anything subscribed");
                // colour → clip, align now, an effect when the catalogue resolves → transition.handoff
                var cfg = new TransitionService.Config(true, ["fade"], 200, 0, false);
                using (var to = new CancellationTokenSource(20000))
                {
                    bool ok = LiascapePlayerMedia.SwitchAndWaitHandoff(a, s, cfg, to.Token).GetAwaiter().GetResult();
                    if (!ok) { fails.Add($"colour→clip (align now): no transition.handoff (corr {LiascapePlayerMedia.LastCorr})"); return; }
                }
                Phase("colour→clip handoff (align now)");
                if (LiascapePlayerMedia.EventOutcomes <= outcomes0) fails.Add("colour→clip handoff came from the log poll, not the subscribed event");
                if (LiascapePlayerMedia.CurrentPath() != a) fails.Add($"CurrentPath after colour→clip = {LiascapePlayerMedia.CurrentPath() ?? "null"}, want a.mp4");

                // dispatch-level translation end to end: mpv `volume 50` → srcs:*.gain.user −18.06 dB
                LiascapePlayerMedia.Mpv(["set_property", "volume", 50]);
                LiascapePlayerMedia.Drain().Wait(5000); // property sets are queued (never on the caller's thread)
                var gu = client.Call("get", new Dictionary<string, object?> { ["path"] = "cur:*.gain.user" }).GetProperty("value").GetDouble();
                if (Math.Abs(gu - (-18.0618)) > 1e-3) fails.Add($"volume 50 via Mpv → cur gain.user {gu}, want -18.06");
                if (LiascapePlayerMedia.Query("time_pos") is not double) fails.Add("Query(time_pos) = null on a playing clip");

                // Speed storm leftover: a slider burst past the queue cap behind a slow command — the
                // NEWEST value must be the one that lands (coalesced per target + property), never
                // dropped at the cap (failing shape: sets past 256 refused, the last one included).
                _ = LiascapePlayerMedia.Queue(() => { Thread.Sleep(600); return 0; });
                for (int i = 0; i < LiascapePlayerMedia.MaxQueueDepth + 60; i++) LiascapePlayerMedia.Mpv(["set_property", "volume", 20 + i % 40]);
                LiascapePlayerMedia.Mpv(["set_property", "volume", 77]);
                int depthAtBurst = LiascapePlayerMedia.QueueDepth;
                LiascapePlayerMedia.Drain().Wait(20000);
                var gu77 = client.Call("get", new Dictionary<string, object?> { ["path"] = "cur:*.gain.user" }).GetProperty("value").GetDouble();
                if (Math.Abs(gu77 - MpvPropertyMap.VolumeDb(77)) > 1e-3)
                    fails.Add($"queue cap: the newest volume set didn't land — gain.user {gu77:0.###}, want {MpvPropertyMap.VolumeDb(77):0.###} (depth at the burst {depthAtBurst})");
                if (depthAtBurst > 3) fails.Add($"queue cap: a burst of {LiascapePlayerMedia.MaxQueueDepth + 61} sets of ONE property queued {depthAtBurst} commands (want them coalesced: the slow one + 1)");
                Phase($"coalesced slider burst: depth {depthAtBurst}, landed gain.user {gu77:0.##}");

                // /preview round trips (speed storm): a drag value costs ONE `set` per source — not a
                // `state` read for the path → source ids (+ `get cur:*.path` without paths) every time.
                // The map is cached until the graph changes (failing shape: 2 requests per value).
                LiascapePlayerMedia.Preview(30, null, [a]); LiascapePlayerMedia.Drain().Wait(2000); // may (re)read the map once
                long req0 = client.RequestCount; int reads0 = LiascapePlayerMedia.SourceMapReads;
                const int nPrev = 20;
                for (int i = 0; i < nPrev; i++) { LiascapePlayerMedia.Preview(31 + i, null, [a]); LiascapePlayerMedia.Drain().Wait(2000); }
                double perPreview = (client.RequestCount - req0) / (double)nPrev;
                var guPrev = client.Call("get", new Dictionary<string, object?> { ["path"] = "cur:*.gain.user" }).GetProperty("value").GetDouble();
                if (perPreview > 1.05) fails.Add($"/preview costs {perPreview:0.##} requests per value (want 1: one `set` on the cached source; map reads {LiascapePlayerMedia.SourceMapReads - reads0})");
                if (Math.Abs(guPrev - MpvPropertyMap.VolumeDb(50)) > 1e-3) fails.Add($"/preview's last value didn't land: gain.user {guPrev:0.###}, want {MpvPropertyMap.VolumeDb(50):0.###}");
                Phase($"/preview: {perPreview:0.##} requests per value over {nPrev} (map reads {LiascapePlayerMedia.SourceMapReads - reads0})");

                // Speed storm: the storm's global phase clears every playlist item's speed override in a loop
                // (315 × /library/speed). With a key per item (`override:<path>`, never coalescing) the queue hits its
                // cap with the player answering fast: ≥ 256 pending, and the next one dropped (whichever item it is —
                // the PLAYING one's included). A burst of per-item overrides
                // behind a slow command must stay a handful of commands and every item's pass (the playing one last
                // here) must land. Failing shape: depth 256, a's override dropped (its speed stays the preview's).
                {
                    double eff = Math.Clamp(LibraryService.ReadSpeedOverride(a) ?? SettingsService.Load().Speed, 0.1, 4.0);
                    double transient = Math.Abs(eff - 2.0) > 0.1 ? 2.0 : 3.0;
                    LiascapePlayerMedia.Preview(null, transient, [a]); LiascapePlayerMedia.Drain().Wait(2000);
                    _ = LiascapePlayerMedia.Queue(() => { Thread.Sleep(600); return 0; });
                    for (int i = 0; i < LiascapePlayerMedia.MaxQueueDepth + 60; i++)
                        LiascapePlayerMedia.ApplyOverride(Path.Combine(tmp, $"not-playing-{i}.mp4"));
                    LiascapePlayerMedia.ApplyOverride(a);
                    int depthOv = LiascapePlayerMedia.QueueDepth;
                    LiascapePlayerMedia.Drain().Wait(20000);
                    var spOv = client.Call("get", new Dictionary<string, object?> { ["path"] = "cur:*.speed" }).GetProperty("value").GetDouble();
                    if (depthOv > 3) fails.Add($"queue cap: {LiascapePlayerMedia.MaxQueueDepth + 61} per-item overrides (/library/speed of every item) queued {depthOv} commands (want them coalesced: the slow one + 1)");
                    if (Math.Abs(spOv - eff) > 1e-3) fails.Add($"queue cap: the playing item's override pass didn't land after a per-item burst — speed {spOv:0.###}, want {eff:0.###} (depth at the burst {depthOv})");
                    Phase($"per-item override burst: depth {depthOv}, playing speed {spOv:0.##} (want {eff:0.##})");
                }

                // the effective-settings resolver's diff (player-adapter.md § Targeting): a full pass over a source
                // that already runs every effective value costs its one `state` read and sends nothing; a value
                // another client changed behind our back is put back by the next full pass
                var spBefore = client.Call("get", new Dictionary<string, object?> { ["path"] = "cur:*.speed" }).GetProperty("value").GetDouble();
                LiascapePlayerMedia.ApplyEffective(); LiascapePlayerMedia.Drain().Wait(2000); // A now runs the settings' own values
                long rq0 = client.RequestCount;
                LiascapePlayerMedia.ApplyEffective(); LiascapePlayerMedia.Drain().Wait(2000);
                long noop = client.RequestCount - rq0;
                if (noop != 1) fails.Add($"a no-op resolver pass cost {noop} requests (want 1: the `state` read, no `set`)");
                var behind = new LiascapePlayerClient(sock) { AutoSpawn = false };
                behind.Call("set", new Dictionary<string, object?> { ["path"] = "cur:*.speed", ["value"] = 2.5 });
                LiascapePlayerMedia.ApplyEffective(); LiascapePlayerMedia.Drain().Wait(2000);
                var spBack = client.Call("get", new Dictionary<string, object?> { ["path"] = "cur:*.speed" }).GetProperty("value").GetDouble();
                double spWant = Math.Clamp(SettingsService.Load().Speed, 0.1, 4.0);
                if (Math.Abs(spBack - spWant) > 1e-6) fails.Add($"a full resolver pass left another client's speed 2.5 (speed {spBack}, want {spWant})");
                else Phase($"resolver: a no-op pass costs {noop} request; another client's speed change put back");
                behind.Call("set", new Dictionary<string, object?> { ["path"] = "cur:*.speed", ["value"] = spBefore }); // the clip's timing below stays as it was
                LiascapePlayerMedia.InvalidateSources(); // …and no cached value pretends otherwise
                LiascapePlayerMedia.Mpv(["set_property", "volume", 50]); LiascapePlayerMedia.Drain().Wait(2000); // back to the global (srcs:*)

                // transitions OFF: a cut
                using (var to = new CancellationTokenSource(30000))
                {
                    bool ok = LiascapePlayerMedia.SwitchAndWaitHandoff(b, s, null, to.Token).GetAwaiter().GetResult();
                    if (!ok) { fails.Add($"clip→clip cut: no transition.handoff (corr {LiascapePlayerMedia.LastCorr})"); return; }
                }
                Phase("clip→clip cut handoff");
                if (LiascapePlayerMedia.CurrentPath() != b) fails.Add($"CurrentPath after cut = {LiascapePlayerMedia.CurrentPath() ?? "null"}, want b.mp4");

                // the source map is invalidated by a switch: b's NEW source (absent from the map read
                // while a played) gets the preview
                LiascapePlayerMedia.Preview(44, null, [b]); LiascapePlayerMedia.Drain().Wait(2000);
                var guB = client.Call("get", new Dictionary<string, object?> { ["path"] = "cur:*.gain.user" }).GetProperty("value").GetDouble();
                if (Math.Abs(guB - MpvPropertyMap.VolumeDb(44)) > 1e-3) fails.Add($"/preview after a switch missed the new source: gain.user {guB:0.###}, want {MpvPropertyMap.VolumeDb(44):0.###}");
                // …and by ANOTHER client's switch (a pending B nobody here requested), through its event
                var foreign = new LiascapePlayerClient(sock) { AutoSpawn = false };
                int epoch0 = LiascapePlayerMedia.SourceEpoch;
                var fr = foreign.Call("transition", new Dictionary<string, object?>
                {
                    ["outputs"] = "out:*",
                    ["to"] = new Dictionary<string, object?> { ["path"] = a, ["loop"] = true },
                    ["align"] = "end",
                });
                string fCorr = fr.GetProperty("corr").GetString()!, fB = fr.GetProperty("to").GetString()!;
                var esw = Stopwatch.StartNew();
                while (LiascapePlayerMedia.SourceEpoch == epoch0 && esw.ElapsedMilliseconds < 3000) Thread.Sleep(10);
                LiascapePlayerMedia.Preview(55, null, [a]); LiascapePlayerMedia.Drain().Wait(2000);
                var guF = client.Call("get", new Dictionary<string, object?> { ["path"] = $"{fB}.gain.user" }).GetProperty("value").GetDouble();
                if (LiascapePlayerMedia.SourceEpoch == epoch0) fails.Add("another client's switch never invalidated the source map (no event within 3 s)");
                if (Math.Abs(guF - MpvPropertyMap.VolumeDb(55)) > 1e-3) fails.Add($"/preview missed another client's pending B {fB}: gain.user {guF:0.###}, want {MpvPropertyMap.VolumeDb(55):0.###}");
                else Phase($"/preview reached a new source after our switch and another client's pending B ({fB})");
                try { foreign.Call("cancel", new Dictionary<string, object?> { ["corr"] = fCorr }); } catch (LiascapePlayerException) { }
                Thread.Sleep(100);
                LiascapePlayerMedia.Mpv(["set_property", "volume", 50]); LiascapePlayerMedia.Drain().Wait(2000);

                // caller cancel → `cancel {corr}` → false, and the player reports it cancelled
                stepping.Reset(); // clock frozen → the effect never ends → the switch stays in flight
                using (var cts = new CancellationTokenSource(400))
                {
                    bool ok = LiascapePlayerMedia.SwitchAndWaitHandoff(a, s, cfg, cts.Token).GetAwaiter().GetResult();
                    if (ok) fails.Add("a cancelled switch returned true");
                }
                Phase("cancelled switch returned");
                var corr = LiascapePlayerMedia.LastCorr;
                var logs = client.Call("logs", new Dictionary<string, object?> { ["corr"] = corr, ["kind_prefix"] = "transition." });
                bool cancelled = logs.GetProperty("events").EnumerateArray().Any(e => e.GetProperty("kind").GetString() == "transition.cancelled");
                if (!cancelled) fails.Add($"cancel {corr}: no transition.cancelled in its log");
                stepping.Set();
                if (LiascapePlayerMedia.CurrentPath() != b) fails.Add("cancel didn't leave A (b.mp4) on screen");

                // a scene folder plays as `kind: scene` (a synthetic one), takes the
                // settings like a video, and the per-monitor scene fps reaches its output live
                var scene = Path.Combine(tmp, "workshop", "900000001");
                SyntheticScene(scene, "{\"pattern\":\"solid\",\"rgb\":[0,128,255],\"native\":[640,360],\"fonts\":[{\"font\":\"Consolas\",\"shown\":\"Cascadia Mono\"}]}");
                using (var to = new CancellationTokenSource(20000))
                {
                    bool ok = LiascapePlayerMedia.SwitchAndWaitHandoff(scene, s, cfg, to.Token).GetAwaiter().GetResult();
                    if (!ok) fails.Add($"clip→scene fade: no transition.handoff (corr {LiascapePlayerMedia.LastCorr})");
                }
                string? Cur(string prop) { try { var v = client.Call("get", new Dictionary<string, object?> { ["path"] = $"cur:*.{prop}" }).GetProperty("value"); return v.ValueKind == JsonValueKind.String ? v.GetString() : v.GetRawText(); } catch (LiascapePlayerException e) { return e.Code; } }
                if (Cur("kind") != "scene" || Cur("ready") != "true" || Cur("preview") != Path.Combine(scene, "preview.png"))
                    fails.Add($"the scene folder plays as kind={Cur("kind")} ready={Cur("ready")} preview={Cur("preview")}, want scene/true/its preview.png");
                else Phase("clip→scene fade: kind scene, ready, preview set");
                // scene.fonts reaches the backend: the synthetic scene's Ready reports a stand-in (its spec's `fonts`), the
                // player's `scene.fonts` names its path, and OnSceneFonts parses it (the path is outside the library: no write)
                var fontsBy = DateTime.UtcNow.AddSeconds(5);
                while (LiascapePlayerMedia.LastSceneFonts?.Path != scene && DateTime.UtcNow < fontsBy) Thread.Sleep(50);
                if (LiascapePlayerMedia.LastSceneFonts is not { } lf || lf.Path != scene || lf.List.Count != 1
                    || lf.List[0].Font != "Consolas" || lf.List[0].Shown != "Cascadia Mono")
                    fails.Add($"scene.fonts never reached the backend for {scene} (last: {JsonSerializer.Serialize(LiascapePlayerMedia.LastSceneFonts?.List)} for {LiascapePlayerMedia.LastSceneFonts?.Path})");
                else Phase("scene.fonts reaches the backend: Consolas shown with Cascadia Mono");
                // the GPU / VRAM settings → the player props, live, diffed
                string PlayerProp(string p) { var v = client.Call("get", new Dictionary<string, object?> { ["path"] = $"player.{p}" }).GetProperty("value"); return v.ValueKind == JsonValueKind.String ? v.GetString()! : v.GetRawText(); }
                var g0 = new AppSettings();
                var g1 = new AppSettings { AutoThrottleScenes = false, LimitVramPerScene = true, SceneVramLimitMib = 1536, SceneVramStopShows = "nothing", VramLowMode = "pause", AllowScenes = true };
                LiascapePlayerMedia.ApplyGpuSettings(g0, g1); LiascapePlayerMedia.Drain().Wait(2000);
                string Gpu() => $"{PlayerProp("scene_throttle")} {PlayerProp("scene_vram_limit_mib")} {PlayerProp("scene_vram_stop_shows")} {PlayerProp("vram_low_mode")} {PlayerProp("scene_spare")}";
                if (Gpu() != "false 1536.0 nothing pause true" && Gpu() != "false 1536 nothing pause true") fails.Add($"ApplyGpuSettings → {Gpu()}, want false 1536 nothing pause true");
                LiascapePlayerMedia.ApplyGpuSettings(g1, g0); LiascapePlayerMedia.Drain().Wait(2000);
                if (Gpu() != "true 0.0 last_frame stop false" && Gpu() != "true 0 last_frame stop false") fails.Add($"ApplyGpuSettings back to the defaults → {Gpu()}, want true 0 last_frame stop false");
                else Phase("ApplyGpuSettings: scene_throttle / scene_vram_limit_mib / scene_vram_stop_shows / vram_low_mode / scene_spare live and back");
                // pause when covered → player.pause_when_covered, live, diffed (the player's own default is off)
                LiascapePlayerMedia.ApplyCoverSetting(g0, new AppSettings { PauseWhenCovered = "fullscreen" }); LiascapePlayerMedia.Drain().Wait(2000);
                if (PlayerProp("pause_when_covered") != "fullscreen") fails.Add($"ApplyCoverSetting(fullscreen) → {PlayerProp("pause_when_covered")}");
                LiascapePlayerMedia.ApplyCoverSetting(new AppSettings { PauseWhenCovered = "fullscreen" }, g0); LiascapePlayerMedia.Drain().Wait(2000);
                if (PlayerProp("pause_when_covered") != "maximized") fails.Add($"ApplyCoverSetting back to the default → {PlayerProp("pause_when_covered")}, want maximized");
                else Phase("ApplyCoverSetting: pause_when_covered live and back");
                using (var to = new CancellationTokenSource(20000))
                {
                    bool ok = LiascapePlayerMedia.SwitchAndWaitHandoff(b, s, null, to.Token).GetAwaiter().GetResult();
                    if (!ok || LiascapePlayerMedia.CurrentPath() != b) fails.Add($"scene→clip cut: handoff={ok}, cur {LiascapePlayerMedia.CurrentPath() ?? "null"}");
                }
                LiascapePlayerMedia.Mpv(["set_property", "volume", 50]); LiascapePlayerMedia.Drain().Wait(2000);

                // a STOPPED player costs one quick timeout, then the stall breaker answers at once.
                // The COMPOSITOR holds the socket (the supervisor never does) — SIGSTOP/SIGCONT it, never
                // the supervisor, which would see no effect at all and prove nothing.
                int compositorPid = client.PlayerPid ?? serve.Id;
                stepping.Reset(); Thread.Sleep(300);
                kill(compositorPid, 19); // SIGSTOP the compositor
                try
                {
                    var q = Stopwatch.StartNew();
                    var p1 = LiascapePlayerMedia.CurrentPath(); long t1 = q.ElapsedMilliseconds; q.Restart();
                    var p2 = LiascapePlayerMedia.CurrentPath(); long t2 = q.ElapsedMilliseconds;
                    LiascapePlayerMedia.Mpv(["set_property", "volume", 80]); long t3 = q.ElapsedMilliseconds - t2;
                    if (p1 != null || p2 != null) fails.Add("a stopped player still answered");
                    if (t1 > 450) fails.Add($"first query to a stopped player took {t1} ms (want ≤ 450: QuickMs + slack)");
                    if (t2 > 50) fails.Add($"query after the timeout took {t2} ms (want the stall breaker: ≤ 50)");
                    if (t3 > 50) fails.Add($"a property set blocked its caller {t3} ms (want queued: ≤ 50)");
                    Phase($"stopped player: query {t1} ms, then {t2} ms (breaker), set returned in {t3} ms");
                }
                finally { kill(compositorPid, 18); } // SIGCONT
                stepping.Set();
                Thread.Sleep(3300); // the breaker re-opens the line 3 s after the timeout
                if (LiascapePlayerMedia.CurrentPath() != b) fails.Add("no recovery after SIGCONT (+3 s breaker window)");
                Phase("recovered after SIGCONT");
                // the reapply: the breaker closing (this is exactly that — the first query above after it
                // reopened) must have fired a reapply, catching up whatever the `volume 80` set during
                // the stall (above) dropped. OnRecovered's Queue(...) is fire-and-forget (by design — it
                // must never block the caller that happened to be the one to notice the recovery), so
                // wait for the chain here before checking/moving on — otherwise this reapply races the
                // NEXT phase's compositor kill below and runs against a player that's already dead again.
                LiascapePlayerMedia.Drain().Wait(2000);
                if (LiascapePlayerMedia.ReapplyCount < 1) fails.Add("R81: no settings reapply after the stall recovered (OnRecovered)");
                else Phase($"R81: stall recovery triggered a reapply ({LiascapePlayerMedia.ReapplyCount}x so far)");

                // I3: the pause is toggled by ANOTHER process (a keybind's one-shot
                // `liascape toggle-pause` — here a second, independent client): this
                // backend has no memory of it, and must never re-assert one. After the supervised
                // restart below (whose snapshot restores `player.paused`) and its reapply, the
                // pause must still be on — not flipped.
                var other = new LiascapePlayerClient(sock) { AutoSpawn = false };
                other.Call("set", new Dictionary<string, object?> { ["path"] = "player.paused", ["value"] = true }, 2000);
                Thread.Sleep(600); // the snapshot is written 250 ms after a change

                // Supervised restart: SIGKILL the COMPOSITOR directly, never the supervisor
                // — the supervisor must see this as a crash and restart its child with a NEW hello.pid
                // (same supervisor_pid) within ~1.5 s (measured on-machine: 150-260 ms).
                int reapplyBeforeRestart = LiascapePlayerMedia.ReapplyCount;
                int deadCompositor = client.PlayerPid ?? -1;
                int priorSupervisor = client.SupervisorPid ?? serve.Id;
                kill(deadCompositor, 9);
                int newCompositor = -1;
                var rsw = Stopwatch.StartNew();
                // Polled with a FRESH client per attempt: a hello that reaches the new compositor before
                // it serves times out, and the shared client's stall breaker would then fail every
                // further attempt for 3 s (under load that alone fails this check).
                while (rsw.ElapsedMilliseconds < 1500)
                {
                    try
                    {
                        var h = new LiascapePlayerClient(sock) { AutoSpawn = false }.Call("hello", null, 300);
                        int hp = h.GetProperty("pid").GetInt32();
                        if (hp != deadCompositor) { newCompositor = hp; break; }
                    }
                    catch (LiascapePlayerException) { }
                    Thread.Sleep(30);
                }
                Phase($"supervised restart: compositor {deadCompositor} -> {newCompositor} in {rsw.ElapsedMilliseconds} ms");
                // …then the shared client must notice it too (its breaker may still be open for ≤ 3 s)
                var nsw = Stopwatch.StartNew();
                while (newCompositor >= 0 && client.PlayerPid != newCompositor && nsw.ElapsedMilliseconds < 4000)
                {
                    try { client.Call("hello", null, 300); } catch (LiascapePlayerException) { }
                    if (client.PlayerPid != newCompositor) Thread.Sleep(50);
                }
                if (newCompositor < 0) fails.Add($"killing the compositor (pid {deadCompositor}) did not yield a new hello.pid within 1.5 s");
                else if (client.PlayerPid != newCompositor) fails.Add($"the shared client never saw the restarted compositor {newCompositor} (still {client.PlayerPid})");
                else if (client.SupervisorPid != priorSupervisor) fails.Add($"after the supervised restart, supervisor_pid {client.SupervisorPid} != {priorSupervisor} (expected the SAME supervisor)");

                // OnRestarted must have queued a reapply of the backend's current effective settings.
                if (newCompositor >= 0)
                {
                    LiascapePlayerMedia.Drain().Wait(2000);
                    if (LiascapePlayerMedia.ReapplyCount <= reapplyBeforeRestart) fails.Add("R81: no settings reapply after the supervised restart (OnRestarted)");
                    else Phase($"R81: supervised restart triggered a reapply ({LiascapePlayerMedia.ReapplyCount}x so far)");
                    var pausedAfter = client.Call("get", new Dictionary<string, object?> { ["path"] = "player.paused" }).GetProperty("value").ValueKind;
                    if (pausedAfter != JsonValueKind.True) fails.Add($"I3: player.paused after the restart + reapply = {pausedAfter}, want true (a pause from another process must survive, never be flipped)");
                    else Phase("I3: a pause set by another process survived the restart + reapply");
                    // and the toggle reads the player's truth: one toggle un-pauses
                    if (!LiascapePlayerMedia.TogglePause()) fails.Add("I3: TogglePause failed after the restart");
                    var pausedToggled = client.Call("get", new Dictionary<string, object?> { ["path"] = "player.paused" }).GetProperty("value").ValueKind;
                    if (pausedToggled != JsonValueKind.False) fails.Add($"I3: one TogglePause after the restart left player.paused = {pausedToggled}, want false");
                }

                // QuitOrKill afterwards must leave NO liascape-player process — neither the (new) compositor
                // nor the supervisor (the old adapter bug: signalling the compositor pid alone while its
                // supervisor lived just made the supervisor restart it again).
                LiascapePlayerMedia.Drain().Wait(3000);
                client.QuitOrKill();
                bool compositorAlive = StillRunning(newCompositor >= 0 ? newCompositor : deadCompositor);
                bool supervisorAlive = StillRunning(priorSupervisor);
                if (compositorAlive || supervisorAlive) fails.Add($"QuitOrKill left a process alive (compositor={compositorAlive}, supervisor={supervisorAlive})");
                else Phase("QuitOrKill left no liascape-player process (compositor and supervisor both gone)");
            }
            finally
            {
                stop.Cancel(); stepping.Set();
                try { pump.Wait(3000); } catch { }
            }
        }
        finally
        {
            try { if (serve is { HasExited: false }) new LiascapePlayerClient(sock) { AutoSpawn = false }.Call("quit", null, 2000); } catch { }
            try { if (serve is { HasExited: false } && !serve.WaitForExit(3000)) serve.Kill(true); } catch { }
            LiascapePlayerClient.ResetShared();
            try { Directory.Delete(tmp, true); } catch { }
        }
    }

    [System.Runtime.InteropServices.DllImport("libc")] private static extern int kill(int pid, int sig);

    // ---- in-place upgrade: the same build through a symlink + a wrapProgram wrapper ---------------------------------
    // The Nix layout: `liascape/libexec/liascape/liascape-player` (what the launcher's LIASCAPE_PLAYER_BIN names) is a
    // symlink into ANOTHER store path, `liascape-player/bin/liascape-player`, a wrapProgram script that execs its sibling
    // `.liascape-player-wrapped` — the running process's exe. Compared by the symlink's own store root, the player the
    // restore just started would read as "out of date" and be restarted at once. Built here as pkg-a/pkg-b in a temp dir
    // (a running process whose exe is pkg-b's `.liascape-player-wrapped`, started through pkg-a's symlink), plus the
    // real installed store paths when they exist.
    private static void StaleThroughWrapperAssertions(List<string> fails)
    {
        string? sleep = null;
        foreach (var dir in (Environment.GetEnvironmentVariable("PATH") ?? "").Split(':'))
            if (dir.Length > 0 && File.Exists(Path.Combine(dir, "sleep"))) { sleep = Path.Combine(dir, "sleep"); break; }
        if (sleep == null) { fails.Add("stale: no `sleep` on PATH to stand in for a player"); return; }
        sleep = new FileInfo(sleep).ResolveLinkTarget(true)?.FullName ?? sleep; // coreutils may be a multi-call binary
        var tmp = Path.Combine(Path.GetTempPath(), $"lsp-stale-{Environment.ProcessId}");
        Process? p = null;
        try
        {
            var old = DateTime.UtcNow.AddHours(-1); // settled builds (a copy < 2 s old is never compared)
            string Wrapped(string pkg)
            {
                var bin = Path.Combine(tmp, pkg, "bin");
                Directory.CreateDirectory(bin);
                var wrapped = Path.Combine(bin, ".liascape-player-wrapped");
                File.Copy(sleep, wrapped, true);
                File.SetUnixFileMode(wrapped, (UnixFileMode)0b111_101_101); // a store copy is read-only
                File.WriteAllText(Path.Combine(bin, "liascape-player"), $"#!/bin/sh\nexec -a sleep '{wrapped}' \"$@\"\n");
                File.SetUnixFileMode(Path.Combine(bin, "liascape-player"), (UnixFileMode)0b111_101_101);
                File.SetLastWriteTimeUtc(wrapped, old);
                File.SetLastWriteTimeUtc(Path.Combine(bin, "liascape-player"), old);
                return Path.Combine(bin, "liascape-player");
            }
            var wrapperB = Wrapped("pkg-b");
            var libexec = Path.Combine(tmp, "pkg-a", "libexec", "liascape");
            Directory.CreateDirectory(libexec);
            var link = Path.Combine(libexec, "liascape-player");
            File.CreateSymbolicLink(link, wrapperB);
            // a different build: pkg-c's wrapped binary is one byte longer
            var wrapperC = Wrapped("pkg-c");
            var wrappedC = Path.Combine(tmp, "pkg-c", "bin", ".liascape-player-wrapped");
            File.AppendAllText(wrappedC, "x");
            File.SetLastWriteTimeUtc(wrappedC, old);
            // a different build with no wrapper (the dev tree's plain binary)
            var plainD = Path.Combine(tmp, "pkg-d", "liascape-player");
            Directory.CreateDirectory(Path.GetDirectoryName(plainD)!);
            File.Copy(wrappedC, plainD, true);
            File.SetUnixFileMode(plainD, (UnixFileMode)0b111_101_101);
            File.SetLastWriteTimeUtc(plainD, old);

            var psi = new ProcessStartInfo(link) { UseShellExecute = false };
            psi.ArgumentList.Add("30");
            p = Process.Start(psi)!;
            string? exe = null;
            var sw = Stopwatch.StartNew();
            while (sw.ElapsedMilliseconds < 3000)
            {
                try { exe = new FileInfo($"/proc/{p.Id}/exe").LinkTarget; } catch { }
                if (exe != null && Path.GetFileName(exe) == ".liascape-player-wrapped") break;
                Thread.Sleep(20);
            }
            if (exe == null || Path.GetFileName(exe) != ".liascape-player-wrapped") { fails.Add($"stale: the wrapper never exec'ed its wrapped binary (exe {exe})"); return; }
            // the round trip's "QuitOrKill left no process" reads liveness the same way: a wrapped player must count
            if (!StillRunning(p.Id)) fails.Add("StillRunning: a live `.liascape-player-wrapped` process reads as gone (QuitOrKill's check would pass vacuously)");
            foreach (var (bin, what) in new[] { (link, "the libexec symlink"), (wrapperB, "the wrapper"), (Path.Combine(tmp, "pkg-b", "bin", ".liascape-player-wrapped"), "the wrapped binary") })
                if (LiascapePlayerClient.StaleReasonFor(p.Id, bin) is string why)
                    fails.Add($"stale: the player started through {what} reads as out of date: {why}");
            if (LiascapePlayerClient.StaleReasonFor(p.Id, wrapperC) == null)
                fails.Add("stale: a different build behind another wrapper reads as current");
            if (LiascapePlayerClient.StaleReasonFor(p.Id, plainD) == null)
                fails.Add("stale: a different plain binary reads as current");

            // the real installed layout (liascape-0.1.0's libexec symlink → liascape-player-0.1.0's wrapper,
            // the process running its `.liascape-player-wrapped`) — only where such a store path exists
            if (Directory.Exists("/nix/store"))
                foreach (var pkg in Directory.EnumerateDirectories("/nix/store", "*-liascape-0.1.0").Take(8))
                {
                    var nixLink = Path.Combine(pkg, "libexec", "liascape", "liascape-player");
                    var target = File.Exists(nixLink) ? new FileInfo(nixLink).ResolveLinkTarget(true)?.FullName : null;
                    if (target == null) continue;
                    var nixWrapped = Path.Combine(Path.GetDirectoryName(target)!, ".liascape-player-wrapped");
                    if (!File.Exists(nixWrapped)) continue;
                    if (LiascapePlayerClient.StaleReasonFor(nixWrapped, nixWrapped, nixLink) is string why)
                        fails.Add($"stale: {nixLink}'s own player reads as out of date: {why}");
                }
        }
        catch (Exception e) { fails.Add($"stale: {e.GetType().Name}: {e.Message}"); }
        finally
        {
            try { p?.Kill(); p?.WaitForExit(2000); } catch { }
            try { Directory.Delete(tmp, true); } catch { }
        }
    }

    // ---- a player that is still starting is waited for, never "stalled" (a cold boot) ----------------------------
    // The player binds its socket first, then starts (PipeWire bus ≤ 500 ms, EGL, CUDA…) and answers ~1 s later. A
    // request from another process in that window (the app opening during a restore, its `IsPlaying` a 300 ms `get`) must
    // not time out its greeting `hello` and open the stall breaker (the `get` itself sent and timing out again), which
    // fails every request fast for 3 s. A fake player here binds and answers only 1 s later.
    private sealed class SlowStartPlayer : IDisposable
    {
        private readonly Socket _l;
        private readonly long _answerAt;
        public volatile bool Stalled;
        public string Path { get; }
        public SlowStartPlayer(string path, int answerAfterMs)
        {
            Path = path;
            _l = new Socket(AddressFamily.Unix, SocketType.Stream, ProtocolType.Unspecified);
            _l.Bind(new UnixDomainSocketEndPoint(path));
            _l.Listen(16);
            _answerAt = Environment.TickCount64 + answerAfterMs;
            new Thread(() =>
            {
                while (true)
                {
                    Socket c;
                    try { c = _l.Accept(); } catch { return; }
                    new Thread(() => Serve(c)) { IsBackground = true }.Start();
                }
            }) { IsBackground = true }.Start();
        }
        private void Serve(Socket c)
        {
            try
            {
                using var ns = new NetworkStream(c, ownsSocket: true);
                using var rd = new StreamReader(ns);
                string? line;
                while ((line = rd.ReadLine()) != null)
                {
                    var wait = _answerAt - Environment.TickCount64;
                    if (wait > 0) Thread.Sleep((int)wait);
                    while (Stalled) Thread.Sleep(10);
                    using var doc = JsonDocument.Parse(line);
                    var id = doc.RootElement.GetProperty("id").GetInt64();
                    var cmd = doc.RootElement.GetProperty("cmd").GetString();
                    var result = cmd == "hello" ? $"{{\"pid\":{Environment.ProcessId},\"capabilities\":[]}}" : "{\"value\":\"/x.mp4\"}";
                    var reply = System.Text.Encoding.UTF8.GetBytes($"{{\"id\":{id},\"ok\":true,\"result\":{result}}}\n");
                    ns.Write(reply);
                }
            }
            catch { }
        }
        public void Dispose() { try { _l.Dispose(); } catch { } try { File.Delete(Path); } catch { } }
    }

    private static void StartupGraceAssertions(List<string> fails)
    {
        var tmp = Path.Combine("/tmp", $"lsp-grace-{Environment.ProcessId}");
        Directory.CreateDirectory(tmp);
        try
        {
            var get = new Dictionary<string, object?> { ["path"] = "cur:*.path" };
            // 1. a quick query from a client (process) that never talked to this player, sent the moment its socket
            //    exists, while a second thread of the same client asks too: both wait for its first answer
            using (var fake = new SlowStartPlayer(Path.Combine(tmp, "a.sock"), 1000))
            {
                var client = new LiascapePlayerClient(fake.Path) { AutoSpawn = false };
                string? err1 = null, err2 = null;
                var sw = Stopwatch.StartNew();
                var t2 = new Thread(() =>
                {
                    Thread.Sleep(50);
                    try { client.Call("hello", null, LiascapePlayerClient.QuickMs); } catch (LiascapePlayerException e) { err2 = e.ToString(); }
                });
                t2.Start();
                try { client.Call("get", get, LiascapePlayerClient.QuickMs); } catch (LiascapePlayerException e) { err1 = e.ToString(); }
                t2.Join(10_000);
                if (err1 != null) fails.Add($"startup: a quick `get` to a starting player failed after {sw.ElapsedMilliseconds} ms: {err1}");
                if (err2 != null) fails.Add($"startup: a parallel quick `hello` to a starting player failed: {err2}");
                if (client.IsStalled) fails.Add("startup: a starting player opened the stall breaker");
                // 2. the breaker still guards a RUNNING player that stalls: one QuickMs timeout, then fail-fast
                fake.Stalled = true;
                sw.Restart();
                try { client.Call("get", get, LiascapePlayerClient.QuickMs); fails.Add("startup: a stalled running player answered?"); }
                catch (LiascapePlayerException) { }
                if (sw.ElapsedMilliseconds > 450) fails.Add($"startup: a stalled running player took {sw.ElapsedMilliseconds} ms to fail (QuickMs = {LiascapePlayerClient.QuickMs}; the startup grace must not apply to a player that answered)");
                if (!client.IsStalled) fails.Add("startup: a stalled running player did not open the stall breaker");
                fake.Stalled = false;
            }
            // 3. a request while THIS process is starting the player (EnsureRunning's spawn, the socket not bound yet)
            //    waits for the socket instead of failing with "no player"
            {
                var sock = Path.Combine(tmp, "b.sock");
                var client = new LiascapePlayerClient(sock) { AutoSpawn = false };
                client.BeginStarting(5000);
                SlowStartPlayer? fake = null;
                var binder = new Thread(() => { Thread.Sleep(300); fake = new SlowStartPlayer(sock, 700); });
                binder.Start();
                var sw = Stopwatch.StartNew();
                try { client.Call("get", get, LiascapePlayerClient.QuickMs); }
                catch (LiascapePlayerException e) { fails.Add($"startup: a quick `get` while this process starts the player failed after {sw.ElapsedMilliseconds} ms: {e}"); }
                client.EndStarting();
                binder.Join();
                fake?.Dispose();
            }
        }
        catch (Exception e) { fails.Add($"startup: {e.GetType().Name}: {e.Message}"); }
        finally { try { Directory.Delete(tmp, true); } catch { } }
    }

    // ---- a hello's low-VRAM snapshot never undoes a live low-VRAM event (the now-playing line's notice) -----------------
    // A `hello` answers on the request connection, the `vram.*` events come on the event connection: a hello answered
    // just before `vram.switch_ended` (or `vram.released`) used to be applied after that event, putting the ended notice
    // back on the now-playing line until the next event. A fake player here applies the live event (as the event thread
    // does) after the hello was asked and before its answer, which still carries the older snapshot. And a restarted
    // player's hello (a new pid, no `vram_switch`: the player keeps no notice over a restart) clears the notice.
    private sealed class ScriptedPlayer : IDisposable
    {
        private readonly Socket _l;
        public string Path { get; }
        // the `result` object answered to each command
        public volatile Func<string, string> Result = _ => "{}";
        // runs after a request was read, before its answer is sent
        public volatile Action<string>? BeforeAnswer;
        // the error code a command is refused with (null: answered)
        public volatile Func<string, string?> Refuses = _ => null;
        // every request read: its command and its args as JSON
        public readonly System.Collections.Concurrent.ConcurrentQueue<(string Cmd, string Args)> Asked = new();
        public ScriptedPlayer(string path)
        {
            Path = path;
            _l = new Socket(AddressFamily.Unix, SocketType.Stream, ProtocolType.Unspecified);
            _l.Bind(new UnixDomainSocketEndPoint(path));
            _l.Listen(16);
            new Thread(() =>
            {
                while (true)
                {
                    Socket c;
                    try { c = _l.Accept(); } catch { return; }
                    new Thread(() => Serve(c)) { IsBackground = true }.Start();
                }
            }) { IsBackground = true }.Start();
        }
        private void Serve(Socket c)
        {
            try
            {
                using var ns = new NetworkStream(c, ownsSocket: true);
                using var rd = new StreamReader(ns);
                string? line;
                while ((line = rd.ReadLine()) != null)
                {
                    using var doc = JsonDocument.Parse(line);
                    var id = doc.RootElement.GetProperty("id").GetInt64();
                    var cmd = doc.RootElement.GetProperty("cmd").GetString() ?? "";
                    Asked.Enqueue((cmd, doc.RootElement.TryGetProperty("args", out var args) ? args.GetRawText() : ""));
                    BeforeAnswer?.Invoke(cmd);
                    ns.Write(System.Text.Encoding.UTF8.GetBytes(Refuses(cmd) is string code
                        ? $"{{\"id\":{id},\"ok\":false,\"error\":{{\"code\":\"{code}\",\"message\":\"{cmd}\",\"hint\":\"\"}}}}\n"
                        : $"{{\"id\":{id},\"ok\":true,\"result\":{Result(cmd)}}}\n"));
                }
            }
            catch { }
        }
        public void Dispose() { try { _l.Dispose(); } catch { } try { File.Delete(Path); } catch { } }
    }

    // ---- a Play's switch that went out unheard keeps the restart's announcement ---------------------------------
    // A Play that starts the player waits ≤ 1 s for the event subscription (LiascapePlayerMedia.Ready). One that went out
    // without it can't count on its `transition.started` reaching the pages, so the restart's announcement of what plays
    // must not be held back for it (the pressed Play's "Starting" would stay until its 60 s backstop). A fake player here
    // answers every request and acks the subscription, or never does.
    private sealed class PlayAnswerPlayer : IDisposable
    {
        private readonly Socket _l;
        public string Path { get; }
        public PlayAnswerPlayer(string path, bool ackSubscribe)
        {
            Path = path;
            _l = new Socket(AddressFamily.Unix, SocketType.Stream, ProtocolType.Unspecified);
            _l.Bind(new UnixDomainSocketEndPoint(path));
            _l.Listen(16);
            new Thread(() =>
            {
                while (true)
                {
                    Socket c;
                    try { c = _l.Accept(); } catch { return; }
                    new Thread(() => Serve(c, ackSubscribe)) { IsBackground = true }.Start();
                }
            }) { IsBackground = true }.Start();
        }
        private static void Serve(Socket c, bool ackSubscribe)
        {
            try
            {
                using var ns = new NetworkStream(c, ownsSocket: true);
                using var rd = new StreamReader(ns);
                string? line;
                while ((line = rd.ReadLine()) != null)
                {
                    using var doc = JsonDocument.Parse(line);
                    var idEl = doc.RootElement.GetProperty("id");
                    var cmd = doc.RootElement.GetProperty("cmd").GetString();
                    if (cmd == "subscribe" && !ackSubscribe) continue; // a player whose loop hasn't got to it yet
                    var id = idEl.ValueKind == JsonValueKind.String ? JsonSerializer.Serialize(idEl.GetString()) : idEl.GetRawText();
                    // pid 1: a process that exists and is no liascape-player (never signalled, never "out of date")
                    var result = cmd switch
                    {
                        "hello" => "{\"pid\":1,\"capabilities\":[]}",
                        "program.play" => "{\"corr\":\"tr-1\",\"path\":\"/a.mp4\"}",
                        "get" => "{\"value\":\"name:T\"}",
                        _ => "{}",
                    };
                    ns.Write(System.Text.Encoding.UTF8.GetBytes($"{{\"id\":{id},\"ok\":true,\"result\":{result}}}\n"));
                }
            }
            catch { }
        }
        public void Dispose() { try { _l.Dispose(); } catch { } try { File.Delete(Path); } catch { } }
    }

    // A player stand-in for the program's commands: it keeps one program (its key, items and other props), records every request, and
    // refuses (`Refuse`) or answers late (`DelayMs`), by "<cmd>", or "set:<path>" / "get:<path>", the ones a check names.
    private sealed class ProgramPlayer : IDisposable
    {
        private readonly Socket _l;
        private readonly object _gate = new();
        private readonly List<(string Cmd, string Path, string Value)> _log = new();
        private bool _exists;
        private string _key = "", _items = "null";
        public string Path { get; }
        public HashSet<string> Refuse { get; } = new();
        public Dictionary<string, int> DelayMs { get; } = new();
        // `state.outputs`, as JSON
        public string Outputs { get; set; } = "[]";
        public string Transitions { get; set; } = "[]"; // `state.transitions`
        public string Graph { get; set; } = "{}"; // `state.graph`
        public string Capabilities { get; set; } = "[]";
        // sources by id, in `state.graph` beside a layer on VIRTUAL-<n> showing each: a `set` or `animate` of one is kept
        public SortedDictionary<string, System.Text.Json.Nodes.JsonObject>? Live { get; set; }
        private string Living() => "{" + string.Join(",", Live!.Select((s, i) =>
            $$$"""{{{JsonSerializer.Serialize($"lay:VIRTUAL-{i + 1}:main")}}}:{"kind":"layer","content":"{{{s.Key}}}"},"{{{s.Key}}}":{{{s.Value.ToJsonString()}}}""")) + "}";
        private void Keep(string path, JsonElement v)
        {
            if (Live == null || path.Split('.', 2) is not [var src, var prop] || !Live.TryGetValue(src, out var node)) return;
            if (prop.StartsWith("gain.", StringComparison.Ordinal)) { node = node["gain"]!.AsObject(); prop = prop[5..]; }
            node[prop] = System.Text.Json.Nodes.JsonNode.Parse(v.GetRawText());
        }
        public string LiveProp(string src, string prop) { lock (_gate) return (prop == "normalize" ? Live![src]["gain"]![prop] : Live![src][prop])?.ToJsonString() ?? "null"; }
        public string SpanWith { get; set; } = ""; // the waiting switch that takes an `outputs.span` ("" = set now)
        // other programs it holds, by id: listed and destroyed, nothing else
        public HashSet<string> Also { get; } = new();
        // what each output shows (its connector → a path), in `state.graph`: a `transition` puts its B on its outputs at once.
        // null: `Graph`, and a switch waits
        public Dictionary<string, string>? Shows { get; set; }
        private string Showing() => "{" + string.Join(",", Shows!.Select((s, i) =>
            $$$"""{{{JsonSerializer.Serialize($"lay:{s.Key}:main")}}}:{"kind":"layer","content":"src{{{i}}}"},"src{{{i}}}":{"kind":"video","path":{{{JsonSerializer.Serialize(s.Value)}}}}""")) + "}";
        private string Shown(string outputs, string path)
        {
            using var outs = JsonDocument.Parse(Outputs);
            foreach (var o in outs.RootElement.EnumerateArray())
                if (outputs == "out:*" || outputs == "outs:" + o.GetProperty("group").GetString()) Shows![o.GetProperty("name").GetString()!] = path;
            return $$"""{"corr":"tr-shown-{{++_switches}}"}""";
        }
        // runs after a request was read, before its answer
        public Action<string>? BeforeAnswer { get; set; }
        private readonly string _id; // its program's
        private readonly int _pid;
        private readonly Dictionary<string, string> _props = new(); // its program's other props, as JSON
        private readonly List<Socket> _conns = new();
        // `before`: the process it is a restart of (gone by now, `Gone`), restored exactly, or as `snapshot` had it
        public ProgramPlayer(string path, string id = "prog:main", ProgramPlayer? before = null, ProgramPlayer? snapshot = null)
        {
            Path = path; _id = id; _pid = 1;
            if (before != null)
            {
                _pid = before._pid == 1 ? Environment.ProcessId : 1; // both exist and neither is a liascape-player
                var had = snapshot ?? before;
                lock (had._gate) { _exists = had._exists; _key = had._key; _items = had._items; foreach (var (k, v) in had._props) _props[k] = v; }
                File.Delete(path);
            }
            _l = new Socket(AddressFamily.Unix, SocketType.Stream, ProtocolType.Unspecified);
            _l.Bind(new UnixDomainSocketEndPoint(path));
            _l.Listen(16);
            new Thread(() =>
            {
                while (true)
                {
                    Socket c;
                    try { c = _l.Accept(); } catch { return; }
                    lock (_gate) _conns.Add(c);
                    new Thread(() => Serve(c)) { IsBackground = true }.Start();
                }
            }) { IsBackground = true }.Start();
        }
        public void Clear() { lock (_gate) _log.Clear(); }
        // its program is there already, as a snapshot brings it back
        public void Holds(string key, params string[] paths)
        {
            lock (_gate) { _exists = true; _key = key; _items = JsonSerializer.Serialize(paths.Select(p => new { path = p, props = new { }, skip = false })); }
        }
        public void Held(bool on) { lock (_gate) _props["keep"] = on ? "true" : "false"; }
        // the process is gone: nothing answers, its connections end; a crash leaves its socket file behind
        public void Gone(bool crash)
        {
            Dispose();
            lock (_gate) foreach (var c in _conns) try { c.Shutdown(SocketShutdown.Both); } catch { }
            if (crash) File.WriteAllText(Path, "");
        }
        // a prop of its program, as JSON
        public string Prop(string name) { lock (_gate) return name == "items" ? _items : name == "key" ? JsonSerializer.Serialize(_key) : _props.GetValueOrDefault(name, "null"); }
        // a switch it takes waits for its source, listed as the player lists it, until the check says otherwise
        // (a corr of its own: the adapter remembers which have ended)
        private static int _switches;
        public static string NextCorr => $"tr-layout-{_switches + 1}";
        private string Switching() { var corr = $"tr-layout-{++_switches}"; Transitions = $$"""[{"corr":"{{corr}}","phase":"waiting_ready"}]"""; return $$"""{"corr":"{{corr}}"}"""; }
        private readonly List<NetworkStream> _subs = new();
        // an event to who subscribed
        public void Push(string line) { lock (_gate) foreach (var s in _subs) s.Write(System.Text.Encoding.UTF8.GetBytes(line + "\n")); }
        // a restart without its snapshot: the program is gone from the player
        public void Lose() { lock (_gate) _exists = false; }
        // a restart with an older snapshot: the program under the key it had then
        public void Restored(string key) { lock (_gate) _key = key; }
        public List<(string Cmd, string Path, string Value)> Log() { lock (_gate) return _log.ToList(); }
        public List<string> Sets(string path) => Log().Where(x => x.Cmd == "set" && x.Path == path).Select(x => x.Value).ToList();
        private void Serve(Socket c)
        {
            try
            {
                using var ns = new NetworkStream(c, ownsSocket: true);
                using var rd = new StreamReader(ns);
                string? line;
                while ((line = rd.ReadLine()) != null)
                {
                    using var doc = JsonDocument.Parse(line);
                    var root = doc.RootElement;
                    var idEl = root.GetProperty("id");
                    var cmd = root.GetProperty("cmd").GetString() ?? "";
                    var args = root.TryGetProperty("args", out var a) && a.ValueKind == JsonValueKind.Object ? a : default;
                    string Arg(string n) => args.ValueKind == JsonValueKind.Object && args.TryGetProperty(n, out var v)
                        ? (v.ValueKind == JsonValueKind.String ? v.GetString() ?? "" : v.GetRawText()) : "";
                    var path = Arg("path");
                    lock (_gate) _log.Add((cmd, path, cmd is "create" or "program.rekey" or "program.play" or "outputs.span" or "transition" && args.ValueKind == JsonValueKind.Object ? args.GetRawText() : Arg(cmd == "destroy" ? "id" : "value") + (Arg("switch_follows") == "true" ? ", switch_follows" : "")));
                    var id = idEl.ValueKind == JsonValueKind.String ? JsonSerializer.Serialize(idEl.GetString()) : idEl.GetRawText();
                    BeforeAnswer?.Invoke(cmd);
                    if (DelayMs.TryGetValue(cmd is "set" or "get" ? cmd + ":" + path : cmd, out var ms)) Thread.Sleep(ms);
                    string reply;
                    if (Refuse.Contains(cmd == "set" ? "set:" + path : cmd))
                        reply = $"{{\"id\":{id},\"ok\":false,\"error\":{{\"code\":\"invalid\",\"message\":\"refused by the check\"}}}}";
                    else
                    {
                        string? result;
                        lock (_gate)
                        {
                            if (cmd is "set" or "animate") Keep(path, args.GetProperty(cmd == "set" ? "value" : "to"));
                            result = cmd switch
                            {
                                "hello" => $"{{\"pid\":{_pid},\"capabilities\":{Capabilities}}}",
                                "state" => $"{{\"programs\":[{string.Join(",", (_exists ? Also.Append(_id) : Also).Select(p => $"{{\"id\":\"{p}\"}}"))}],\"outputs\":{Outputs},\"transitions\":{Transitions},\"graph\":{(Live != null ? Living() : Shows != null ? Showing() : Graph)}}}",
                                "transition" when Shows != null => Shown(Arg("outputs"), args.GetProperty("to").GetProperty("path").GetString()!),
                                "transition" => Switching(),
                                "outputs.span" when SpanWith.Length > 0 => $"{{\"targets\":[],\"waiting\":[],\"with\":\"{SpanWith}\"}}",
                                "create" => Created(args.GetProperty("props")),
                                "destroy" => _exists && Arg("id") == _id ? Destroyed() : Also.Remove(Arg("id")) ? "{}" : null,
                                "program.rekey" when Arg("key") is { Length: > 0 } k => SetKey(k),
                                "program.rekey" => Moved(args.GetProperty("moves")),
                                "program.play" => "{\"corr\":\"tr-1\",\"path\":\"/a.mp4\"}",
                                "get" when path.StartsWith("prog:", StringComparison.Ordinal) && !(_exists && path.StartsWith(_id + ".", StringComparison.Ordinal)) => null,
                                "get" when path == _id + ".key" => $"{{\"value\":{JsonSerializer.Serialize(_key)}}}",
                                "get" when path == _id + ".items" => $"{{\"value\":{_items}}}",
                                "get" when path.StartsWith(_id + ".", StringComparison.Ordinal) && _props.TryGetValue(path[(_id.Length + 1)..], out var had) => $"{{\"value\":{had}}}",
                                "get" => "{\"value\":null}",
                                "set" when path == _id + ".key" => SetKey(Arg("value")),
                                "set" when path == _id + ".items" => SetItems(Arg("value")),
                                "set" when path.StartsWith(_id + ".", StringComparison.Ordinal) => SetOther(path[(_id.Length + 1)..], args.GetProperty("value").GetRawText()),
                                _ => "{}",
                            };
                        }
                        reply = result == null
                            ? $"{{\"id\":{id},\"ok\":false,\"error\":{{\"code\":\"no_such_node\",\"message\":\"no such node\"}}}}"
                            : $"{{\"id\":{id},\"ok\":true,\"result\":{result}}}";
                    }
                    ns.Write(System.Text.Encoding.UTF8.GetBytes(reply + "\n"));
                    if (cmd == "subscribe") lock (_gate) _subs.Add(ns);
                }
            }
            catch { }
        }
        private string SetOther(string prop, string json) { _props[prop] = json; return "{}"; }
        private string Created(JsonElement props)
        {
            _exists = true;
            foreach (var p in props.EnumerateObject()) if (p.Name is not ("key" or "items")) _props[p.Name] = p.Value.GetRawText();
            _key = props.GetProperty("key").GetString() ?? "";
            return SetItems(props.GetProperty("items").GetRawText());
        }
        private string Destroyed() { _exists = false; return "{}"; }
        private string SetKey(string k) { _key = k; return "{}"; }
        private string Moved(JsonElement moves)
        {
            foreach (var m in moves.EnumerateArray()) if (m.GetProperty("from").GetString() == _key) _key = m.GetProperty("to").GetString() ?? "";
            return "{}";
        }
        private string SetItems(string json) { _items = json; return "{}"; }
        public void Dispose() { try { _l.Dispose(); } catch { } try { File.Delete(Path); } catch { } }
    }

    // ---- the program's commands on the player: the newest playlist key wins, no items go under a key the player refused,
    // queued commands wait at most QuickMs (player-adapter.md § Threading), and an End during a reapply stays ended -----
    private static void ProgramCommandAssertions(List<string> fails)
    {
        var tmp = Path.Combine("/tmp", $"lsp-progcmd-{Environment.ProcessId}");
        Directory.CreateDirectory(tmp);
        string a = Path.Combine(tmp, "a.mp4"), b = Path.Combine(tmp, "b.mp4"), c = Path.Combine(tmp, "c.mp4");
        LiascapePlayerProgram.Spec SpecOf(string key, params string[] paths) =>
            LiascapePlayerProgram.BuildSpec(paths, new AppSettings(), null, shuffle: false, intervalSeconds: 30, advance: false, key: key);
        // a fresh stand-in and client, the program loaded with key name:A; null when it didn't load
        ProgramPlayer? Loaded(string name)
        {
            var fake = new ProgramPlayer(Path.Combine(tmp, name + ".sock"));
            LiascapePlayerClient.Shared = new LiascapePlayerClient(fake.Path) { AutoSpawn = false };
            var load = LiascapePlayerProgram.Load(SpecOf("name:A", a, b), "start", 0, keepPause: true);
            if (load.Wait(15_000) && load.Result == null) { fake.Clear(); return fake; }
            fails.Add($"program commands ({name}): the program didn't load — {(load.IsCompleted ? load.Result : "no answer in 15 s")}");
            fake.Dispose();
            return null;
        }
        void Done(ProgramPlayer fake) { LiascapePlayerClient.Shared.StopEvents(); LiascapePlayerClient.ResetShared(); fake.Dispose(); }
        try
        {
            // two bar changes behind a slow command, another playlist's key then A's own again: A's key stays (never B's)
            if (Loaded("keys") is { } f1)
            {
                _ = LiascapePlayerMedia.Queue(() => Thread.Sleep(300));
                LiascapePlayerProgram.SetItems([b, c], "name:B");
                LiascapePlayerProgram.SetItems([a, c], "name:A");
                LiascapePlayerMedia.Drain().Wait(5000);
                var keys = f1.Sets("prog:main.key"); var items = f1.Sets("prog:main.items");
                if (keys.Any(k => k == "name:B"))
                    fails.Add($"playlist key: B's key then A's again before the push → the player was sent key(s) {string.Join(", ", keys)} (want A's, or none: A's already plays)");
                if (items.Count == 0 || !items[^1].Contains("c.mp4") || items[^1].Contains("b.mp4"))
                    fails.Add($"playlist key: the push after B then A sent items {string.Join(" | ", items)} (want [a, c])");
                Done(f1);
            }
            // the bar's list under another key goes on as that playlist (`program.rekey {id, key}`), another list is another
            // playlist (`set key`, then its items); a player restored from before the change is told by the reapply the same way
            if (Loaded("identity") is { } f8)
            {
                string Told() => string.Join(" ", f8.Log().Where(x => x.Cmd == "program.rekey" || (x.Cmd == "set" && x.Path is "prog:main.key" or "prog:main.items"))
                    .Select(x => x.Cmd == "program.rekey" ? "rekey" + x.Value.Replace("\"", "") : x.Path[10..] + (x.Path.EndsWith("key") ? "=" + x.Value : "")));
                void Tell(string what, Action change, string want)
                {
                    f8.Clear();
                    change();
                    LiascapePlayerMedia.Drain().Wait(5000);
                    if (Told() is var told && told != want) fails.Add($"playlist key: {what}: told the player `{told}`, want `{want}`");
                }
                Tell("the bar saved as Mix", () => LiascapePlayerProgram.SetItems([a, b], "name:Mix"), "rekey{id:prog:main,key:name:Mix}");
                Tell("another playlist loaded", () => LiascapePlayerProgram.SetItems([b, c], "name:B"), "key=name:B items");
                Tell("…then an edit of it", () => LiascapePlayerProgram.SetItems([b, c, a], "name:B"), "items");
                f8.Restored("bar");
                Tell("restored from before the bar's name", LiascapePlayerProgram.Reapply, "rekey{id:prog:main,key:name:B}");
                f8.Refuse.Add("program.rekey");
                Tell("a player without it", () => LiascapePlayerProgram.SetItems([b, c, a], "name:C"), "rekey{id:prog:main,key:name:C} key=name:C");
                Done(f8);
            }
            // the player refuses the new key: the new items never go under the old key (its resume point is the old playlist's)
            if (Loaded("refused") is { } f2)
            {
                f2.Refuse.Add("set:prog:main.key");
                LiascapePlayerProgram.SetItems([c], "name:C");
                LiascapePlayerMedia.Drain().Wait(5000);
                if (f2.Sets("prog:main.items").Count > 0)
                    fails.Add($"playlist key refused: the items were sent anyway ({string.Join(" | ", f2.Sets("prog:main.items"))}) — under the old playlist's key");
                // …and the reapply sends both, the key first: C's items never go under A's key
                f2.Refuse.Clear(); f2.Clear();
                LiascapePlayerProgram.Reapply();
                LiascapePlayerMedia.Drain().Wait(5000);
                var sent = f2.Log().Where(x => x.Cmd == "set" && x.Path is "prog:main.key" or "prog:main.items").ToList();
                if (sent.Count < 2 || sent[0].Path != "prog:main.key" || sent[0].Value != "name:C" || !sent[1].Value.Contains("c.mp4"))
                    fails.Add($"playlist key refused, then a reapply: sent {string.Join(" | ", sent.Select(x => $"{x.Path} = {x.Value}"))} (want C's key, then C's items)");
                Done(f2);
            }
            // the same, and the player lost the rotation meanwhile: made again as C, not as A with C's items
            if (Loaded("refused-lost") is { } f7)
            {
                f7.Refuse.Add("set:prog:main.key");
                LiascapePlayerProgram.SetItems([c], "name:C");
                LiascapePlayerMedia.Drain().Wait(5000);
                f7.Refuse.Clear(); f7.Lose(); f7.Clear();
                LiascapePlayerProgram.Reapply();
                LiascapePlayerMedia.Drain().Wait(5000);
                var create = f7.Log().FirstOrDefault(x => x.Cmd == "create").Value ?? "";
                if (!create.Contains("name:C") || !create.Contains("c.mp4"))
                    fails.Add($"playlist key refused, then the rotation lost: made again with {create} (want C's key and items)");
                Done(f7);
            }
            // a queued items push and a Play's existence check wait QuickMs for a late player, never 2 s
            if (Loaded("late-set") is { } f3)
            {
                f3.DelayMs["set:prog:main.items"] = 1500;
                var sw = Stopwatch.StartNew();
                LiascapePlayerProgram.SetItems([a, b, c]);
                LiascapePlayerMedia.Drain().Wait(5000);
                if (sw.ElapsedMilliseconds > 1000)
                    fails.Add($"QuickMs: a queued items push waited {sw.ElapsedMilliseconds} ms for a player answering in 1.5 s (want ≤ QuickMs {LiascapePlayerClient.QuickMs} ms)");
                Done(f3);
            }
            if (Loaded("late-get") is { } f4)
            {
                f4.DelayMs["get:prog:main.key"] = 1500;
                var sw = Stopwatch.StartNew();
                var load = LiascapePlayerProgram.Load(SpecOf("name:A", a, c), "start", 0, keepPause: true);
                load.Wait(5000);
                if (sw.ElapsedMilliseconds > 1000)
                    fails.Add($"QuickMs: a Play's existence check waited {sw.ElapsedMilliseconds} ms for a player answering in 1.5 s (want ≤ QuickMs {LiascapePlayerClient.QuickMs} ms)");
                Done(f4);
            }
            // an End that lands while a reapply rebuilds the rotation: it stays ended (never made again on the player)
            if (Loaded("end") is { } f5)
            {
                PlayerProgram.AfterReapplyRead = p => { PlayerProgram.AfterReapplyRead = null; p.End(); };
                LiascapePlayerProgram.Reapply();
                LiascapePlayerMedia.Drain().Wait(5000);
                PlayerProgram.AfterReapplyRead = null;
                var after = f5.Log();
                int destroyAt = after.FindIndex(x => x.Cmd == "destroy");
                bool remade = destroyAt >= 0 && after.Skip(destroyAt).Any(x => x.Cmd is "create" or "program.play");
                if (PlayerProgram.All.Owns || remade)
                    fails.Add($"End during a reapply: the rotation came back ({(remade ? "made again on the player" : "the backend still owns it")}; requests {string.Join(", ", after.Select(x => x.Cmd))})");
                Done(f5);
            }
            // a live edit (the order) that lands while a reapply rebuilds a rotation the player lost: it's made again, in
            // the new order — never left absent
            if (Loaded("edit") is { } f6)
            {
                f6.Lose();
                PlayerProgram.AfterReapplyRead = p => { PlayerProgram.AfterReapplyRead = null; p.SetOrder(true); };
                LiascapePlayerProgram.Reapply();
                LiascapePlayerMedia.Drain().Wait(5000);
                PlayerProgram.AfterReapplyRead = null;
                var after = f6.Log();
                var create = after.FirstOrDefault(x => x.Cmd == "create");
                bool shuffled = (create.Value ?? "").Contains("\"shuffle\"") || f6.Sets("prog:main.order").LastOrDefault() == "shuffle";
                if (create.Cmd == null || !shuffled)
                    fails.Add($"live edit during a reapply: {(create.Cmd == null ? "the lost rotation was never made again" : "made again without the new order")} (requests {string.Join(", ", after.Select(x => x.Cmd))})");
                Done(f6);
            }
        }
        finally
        {
            PlayerProgram.AfterReapplyRead = null;
            LiascapePlayerProgram.Forget();
            LiascapePlayerClient.ResetShared();
            try { Directory.Delete(tmp, true); } catch { }
        }
    }

    // ---- a scene's option shows at once, its sound waits for its loudness --------------------------------------------
    // A scene on two screens, `label` its picture's, `music` and `level` its sounds'; the estimator is a stand-in that
    // answers once `go` exists (a sound never measured). Nothing a sound is bound to, nor the loudness it plays at, may
    // move before that; the rest must. (.claude/rules/backend/player-adapter.md § Scenes and loudness)
    private static void SceneOptionAssertions(List<string> fails)
    {
        var tmp = Path.Combine("/tmp", $"lsp-sceneopt-{Environment.ProcessId}");
        Directory.CreateDirectory(tmp);
        string go = Path.Combine(tmp, "go"), first = Path.Combine(tmp, "first"), cant = Path.Combine(tmp, "cant"), calls = Path.Combine(tmp, "calls"), bin = Path.Combine(tmp, "liascape-player");
        File.WriteAllText(calls, "");
        File.WriteAllText(bin, $$$"""
            #!/bin/sh
            echo "$*" >> {{{calls}}}
            case "$*" in *--sound-props*) [ -e {{{cant}}} ] && exit 1; echo '{"sound_props":["level","music"]}'; exit 0 ;; esac
            # `first`: every configuration but level 5's is done
            case "$*" in *'"level":5'*) ready={{{go}}} ;; *) ready={{{first}}} ;; esac
            i=0; while [ ! -e {{{go}}} ] && [ ! -e "$ready" ] && [ $i -lt 400 ]; do sleep 0.05; i=$((i+1)); done
            case "$*" in *'"level":5'*) fp=level; l=-18 ;; *'"music":true'*) fp=on; l=-10 ;; *) fp=off; l=-20 ;; esac
            echo "{\"fingerprint\":\"$fp\",\"lufs\":$l,\"peak_dbfs\":-30,\"model\":\"lwe\"}"
            """);
        File.SetUnixFileMode(bin, UnixFileMode.UserRead | UnixFileMode.UserWrite | UnixFileMode.UserExecute);
        string? had = Environment.GetEnvironmentVariable("LIASCAPE_PLAYER_BIN");
        Environment.SetEnvironmentVariable("LIASCAPE_PLAYER_BIN", bin);
        PlayerStatus.ResolveBinary(fresh: true);
        bool normalize = SettingsService.Load().NormalizeAudio; double target = SettingsService.Load().NormalizeTargetLufs;
        SettingsService.Update(s => { s.NormalizeAudio = true; s.NormalizeTargetLufs = -14; });
        string scene = Path.Combine(LibraryStore.Root, "workshop", "900000701"), preset = Path.Combine(LibraryStore.Root, "workshop", "900000702");
        foreach (var d in new[] { scene, preset }) Directory.CreateDirectory(d);
        File.WriteAllText(Path.Combine(scene, "project.json"), """{"type":"scene","general":{"properties":{"label":{"type":"textinput","value":"a"},"music":{"type":"bool","value":false},"level":{"type":"slider","min":0,"max":9,"value":1}}}}""");
        File.WriteAllText(Path.Combine(preset, "project.json"), """{"dependency":"900000701","preset":{"label":"p"}}""");

        void Play(string name, string path, Action<ProgramPlayer> check)
        {
            File.Delete(go); File.Delete(first); File.Delete(cant);
            LibraryStore.Remove(path);
            LibraryStore.SetMeta(path, m => { m.IsScene = true; LibraryService.MergeSceneEstimate(m, "off", new SceneLoudnessEstimate { Lufs = -20, PeakDbfs = -30, Model = "lwe" }); });
            System.Text.Json.Nodes.JsonObject Source() => new()
            {
                ["kind"] = "scene", ["path"] = path, ["gain_effective_db"] = 0, ["loudness_key"] = "off",
                ["scene_props"] = JsonSerializer.SerializeToNode(SceneProperties.PlayerMap(path, null)), ["gain"] = new System.Text.Json.Nodes.JsonObject { ["normalize"] = 6 },
            };
            using var fake = new ProgramPlayer(Path.Combine(tmp, name + ".sock")) { Capabilities = "[\"scene\",\"scene_loudness_key\"]", Live = new() { ["src1"] = Source(), ["src2"] = Source() } };
            LiascapePlayerClient.Shared = new LiascapePlayerClient(fake.Path) { AutoSpawn = false };
            LiascapePlayerClient.Shared.TryCall("state", null, LiascapePlayerClient.QuickMs); // greeted: its capabilities are known
            try { check(fake); }
            finally
            {
                File.WriteAllText(go, "");
                // no change of this one may reach the next one's player
                var sw = Stopwatch.StartNew();
                while (sw.ElapsedMilliseconds < 10_000 && LiascapePlayerMedia.SceneChangesPending) Thread.Sleep(20);
                LiascapePlayerMedia.Drain().Wait(5000);
                fake.Live = []; LiascapePlayerMedia.ApplyEffective(); LiascapePlayerMedia.Drain().Wait(5000); // nor its sources' kept loudness: the next one's have the same ids
                LiascapePlayerClient.Shared.StopEvents(); LiascapePlayerClient.ResetShared();
            }
        }
        string Runs(ProgramPlayer f, string src) =>
            JsonDocument.Parse(f.LiveProp(src, "scene_props")) is var d && d.RootElement is var r
                ? $"label={(r.TryGetProperty("label", out var l) ? l.GetString() : "-")} music={(r.TryGetProperty("music", out var m) && m.GetBoolean() ? "on" : "off")} level={(r.TryGetProperty("level", out var v) ? v.GetDouble() : 1)} key={f.LiveProp(src, "loudness_key").Trim('"')} gain={f.LiveProp(src, "normalize")}" : "";
        // `right`: on the second screen (null = the same on both)
        void Until(ProgramPlayer f, string what, string want, int ms = 3000, string? right = null)
        {
            right ??= want;
            var sw = Stopwatch.StartNew();
            while (sw.ElapsedMilliseconds < ms && (Runs(f, "src1") != want || Runs(f, "src2") != right)) Thread.Sleep(20);
            if (Runs(f, "src1") != want || Runs(f, "src2") != right) fails.Add($"scene option, {what}: {Runs(f, "src1")} | {Runs(f, "src2")}, want {want} | {right} after {ms} ms");
        }
        void Stays(ProgramPlayer f, string what, string want, string? right = null) { Thread.Sleep(300); LiascapePlayerMedia.Drain().Wait(5000); Until(f, what, want, 0, right); }
        void Refused(string path) { if (Liascape.Web.AppOps.SetSceneProp(new(path, "level", JsonSerializer.SerializeToElement("no number"))) == null) fails.Add("scene option: a refused value was saved, this proves nothing"); }
        void Measured(string path, string fp)
        {
            if (!SpinWait.SpinUntil(() => LibraryStore.GetMeta(path)?.SceneLoudnessFp == fp, 5000)) fails.Add($"scene option: {fp} was never stored, this proves nothing");
        }
        // each screen with values of its own; `second` = the other one's id
        void PerScreen(ProgramPlayer f, string path, Action<string> check)
        {
            void Sync() => LiascapePlayerScreens.SyncNow(LiascapePlayerClient.Shared, reconcile: false);
            f.Outputs = """[{"name":"VIRTUAL-1","group":"all","enabled":true},{"name":"VIRTUAL-2","group":"all","enabled":true}]""";
            Sync();
            ScreensService.Update(s => s.Screens.First(x => x.Connector == "VIRTUAL-2").Follow = false);
            Sync();
            LibraryService.SetPerScreen(path, true, out _);
            try { check(ScreensService.Load().Screens.First(x => x.Connector == "VIRTUAL-2").Id); }
            finally { f.Outputs = "[]"; Sync(); ScreensService.Update(s => s.Screens = []); }
        }
        void Click(string path, string name, object value, string? place = null)
        {
            if (Liascape.Web.AppOps.SetSceneProp(new(path, name, JsonSerializer.SerializeToElement(value), Place: place)) is { } err) fails.Add($"scene option: {name}={value} refused ({err})");
        }
        void Drag(string path, string name, object value, string? place = null) => Liascape.Web.AppOps.PreviewSceneProp(new(path, name, JsonSerializer.SerializeToElement(value), Place: place));
        string Starts(string path, string prop) => JsonSerializer.Serialize(LiascapePlayerMedia.SourceProps(path, SettingsService.Load()).GetValueOrDefault(prop));
        try
        {
            Play("picture", scene, f =>
            {
                Click(scene, "label", "b");
                Until(f, "a text while the estimate runs", "label=b music=off level=1 key=off gain=6");
                Click(scene, "label", "c"); Click(scene, "label", "d");
                Until(f, "clicked again and again: the last one", "label=d music=off level=1 key=off gain=6");
                File.WriteAllText(go, "");
                Stays(f, "its estimate landed", "label=d music=off level=1 key=off gain=6");
            });
            Play("sound", scene, f =>
            {
                Click(scene, "music", true);
                Stays(f, "a sound turned on, not measured yet", "label=- music=off level=1 key=off gain=6");
                Click(scene, "label", "b");
                Until(f, "a text clicked behind it", "label=b music=off level=1 key=off gain=6");
                Drag(scene, "label", "dragged");
                Until(f, "a text dragged behind it", "label=dragged music=off level=1 key=off gain=6");
                LiascapePlayerMedia.ApplyEffective(); LiascapePlayerMedia.ApplySceneLoudness(scene);
                Stays(f, "other passes meanwhile", "label=dragged music=off level=1 key=off gain=6");
                var start = $"{Starts(scene, "scene_props")} {Starts(scene, "loudness_key")} {Starts(scene, "gain.normalize")}";
                if (start != """{"label":"b"} "off" 6""") fails.Add($"scene option, started again before its sound is measured: {start}, want the text, and the sound and loudness from before");
                File.WriteAllText(go, "");
                Until(f, "measured: the sound at its loudness, the drag kept", "label=dragged music=on level=1 key=on gain=-4");
                start = $"{Starts(scene, "scene_props")} {Starts(scene, "loudness_key")} {Starts(scene, "gain.normalize")}";
                if (start != """{"label":"b","music":true} "on" -4""") fails.Add($"scene option, started again once measured: {start}");
            });
            Play("rapid", scene, f =>
            {
                foreach (var on in new[] { true, false, true, false, true }) Click(scene, "music", on);
                Stays(f, "a sound toggled quickly", "label=- music=off level=1 key=off gain=6");
                File.WriteAllText(go, "");
                Until(f, "a sound toggled quickly, measured: the last one", "label=- music=on level=1 key=on gain=-4");
            });
            Play("drag", scene, f =>
            {
                Drag(scene, "level", 5);
                Until(f, "a sound's slider dragged is heard", "label=- music=off level=5 key=off gain=6");
                Click(scene, "level", 5); Click(scene, "label", "b");
                Until(f, "let go: it stays where it was dragged", "label=b music=off level=5 key=off gain=6");
                File.WriteAllText(go, "");
                Until(f, "let go, measured", "label=b music=off level=5 key=level gain=4");
            });
            Play("refused", scene, f =>
            {
                Drag(scene, "label", "dragged");
                Until(f, "a text dragged", "label=dragged music=off level=1 key=off gain=6");
                Refused(scene);
                Stays(f, "a refused one leaves the drag", "label=dragged music=off level=1 key=off gain=6");
                Click(scene, "label", "b"); Click(scene, "music", true); Refused(scene);
                Stays(f, "a refused one behind a saved one: it still waits", "label=b music=off level=1 key=off gain=6");
                File.WriteAllText(go, "");
                Until(f, "after a refused one", "label=b music=on level=1 key=on gain=-4");
            });
            Play("refused last", scene, f =>
            {
                LiascapePlayerMedia.HoldSceneSound(scene);
                File.WriteAllText(go, "");
                Click(scene, "music", true);
                Measured(scene, "on");
                Stays(f, "measured while another save runs", "label=- music=off level=1 key=off gain=6");
                LiascapePlayerMedia.DropSceneSound(scene);
                Until(f, "…which is refused", "label=- music=on level=1 key=on gain=-4");
                LiascapePlayerMedia.HoldSceneSound(scene);
                LibraryStore.SetMeta(scene, m => LibraryService.MergeSceneEstimate(m, "other", new SceneLoudnessEstimate { Lufs = -12, PeakDbfs = -30, Model = "lwe" }));
                LiascapePlayerMedia.ApplySceneLoudness(scene);
                Stays(f, "an estimate landing while a save runs", "label=- music=on level=1 key=on gain=-4");
                LiascapePlayerMedia.DropSceneSound(scene);
                Until(f, "…which is refused: the estimate's configuration", "label=- music=on level=1 key=other gain=-4");
            });
            Play("other drag", scene, f =>
            {
                Click(scene, "music", true); Drag(scene, "label", "dragged");
                Until(f, "a text dragged while a sound waits", "label=dragged music=off level=1 key=off gain=6");
                Click(scene, "level", 5);
                Stays(f, "another option saved during the drag", "label=dragged music=off level=1 key=off gain=6");
                Click(scene, "label", "b");
                Until(f, "the dragged one saved", "label=b music=off level=1 key=off gain=6");
                Drag(scene, "label", "again");
                Until(f, "dragged again", "label=again music=off level=1 key=off gain=6");
                if (Liascape.Web.AppOps.SetSceneProp(new(scene, Reset: true)) is { } err) fails.Add($"scene option: reset refused ({err})");
                Until(f, "every option reset: the dragged one too", "label=a music=off level=1 key=off gain=6");
            });
            Play("drag per screen", scene, f => PerScreen(f, scene, second =>
            {
                Click(scene, "music", true);
                Drag(scene, "label", "all"); Drag(scene, "label", "right", second);
                const string all = "label=all music=off level=1 key=off gain=6", right = "label=right music=off level=1 key=off gain=6";
                Until(f, "dragged everywhere, then on one screen", all, right: right);
                LiascapePlayerMedia.ApplyEffective();
                Stays(f, "…and another pass", all, right);
                Click(scene, "label", "saved", second); Drag(scene, "label", "right", second);
                Click(scene, "level", 2, "all");
                Stays(f, "another option saved on the other screen", all, right);
                File.WriteAllText(go, "");
                Until(f, "…measured", "label=all music=on level=2 key=on gain=-4", right: "label=right music=on level=1 key=on gain=-4");
            }));
            Play("target", scene, f => PerScreen(f, scene, second =>
            {
                File.WriteAllText(go, "");
                Click(scene, "level", 5, second);
                Until(f, "a sound of one screen's own", "label=- music=off level=1 key=off gain=6", right: "label=- music=off level=5 key=level gain=4");
                while (LiascapePlayerMedia.SceneChangesPending) Thread.Sleep(20);
                File.Delete(go); File.WriteAllText(first, "");
                Click(scene, "music", true);
                Measured(scene, "on");
                SettingsService.Update(s => s.NormalizeTargetLufs = -20);
                LiascapePlayerMedia.ApplyEffective();
                Stays(f, "the normalization target, one screen measured and the other not: for the sound each plays", "label=- music=off level=1 key=off gain=0", "label=- music=off level=5 key=level gain=-2");
                File.WriteAllText(go, "");
                Until(f, "…both measured", "label=- music=on level=1 key=on gain=-10", right: "label=- music=on level=5 key=level gain=-2");
                SettingsService.Update(s => s.NormalizeTargetLufs = -14);
            }));
            Play("unknown", scene, f =>
            {
                File.WriteAllText(cant, "");
                Click(scene, "label", "b"); Click(scene, "music", true);
                Stays(f, "its sounds' options can't be read: all wait", "label=- music=off level=1 key=off gain=6");
                File.WriteAllText(go, "");
                Until(f, "…and come with the estimate", "label=b music=on level=1 key=on gain=-4");
            });
            Play("preset", preset, f =>
            {
                File.WriteAllText(calls, "");
                Click(preset, "music", true); Click(preset, "label", "b");
                Until(f, "a preset's text while its sound waits", "label=b music=off level=1 key=off gain=6");
                if (!File.ReadAllText(calls).Contains($"scene-loudness {scene} --sound-props")) fails.Add($"scene option: a preset's sounds were not read from its base ({File.ReadAllText(calls)})");
                File.WriteAllText(go, "");
                Until(f, "a preset's sound, measured", "label=b music=on level=1 key=on gain=-4");
            });
        }
        finally
        {
            Environment.SetEnvironmentVariable("LIASCAPE_PLAYER_BIN", had);
            PlayerStatus.ResolveBinary(fresh: true);
            SettingsService.Update(s => { s.NormalizeAudio = normalize; s.NormalizeTargetLufs = target; });
            foreach (var d in new[] { scene, preset }) { LibraryStore.Remove(d); Directory.Delete(d, true); }
            try { Directory.Delete(tmp, true); } catch { }
        }
    }

    // ---- a stop that didn't reach the player is checked on every output this backend stopped ---------------------------
    private static void StopScopeAssertions(List<string> fails)
    {
        static string Show((bool Check, IReadOnlyList<string>? Conns) r) => !r.Check ? "skip" : r.Conns == null ? "every output" : string.Join(",", r.Conns.Order());
        var both = LiascapePlayerMedia.StopScope(liveSince: false, ownTargets: 2, allConns: [], stoppedOwn: [["VIRTUAL-1"], ["VIRTUAL-2"]]);
        if (Show(both) != "VIRTUAL-1,VIRTUAL-2")
            fails.Add($"lost stop, every screen on its own wallpaper: checked on {Show(both)} (want both screens' outputs)");
        var mixed = LiascapePlayerMedia.StopScope(false, 1, ["VIRTUAL-1"], [["VIRTUAL-2"]]);
        if (Show(mixed) != "VIRTUAL-1,VIRTUAL-2")
            fails.Add($"lost stop, one screen on All and one of its own: checked on {Show(mixed)} (want both)");
        if (Show(LiascapePlayerMedia.StopScope(false, 0, [], [])) != "every output")
            fails.Add("lost stop, no screen of its own: not checked on every output");
        if (LiascapePlayerMedia.StopScope(true, 2, [], [["VIRTUAL-1"]]).Check)
            fails.Add("lost stop after a wallpaper of ours went on a screen: the stop would end it too");
    }

    // ---- a screen sync the player refused: the group it still has is the one known, and the next sync tries again --------
    private static void ScreenSyncAssertions(List<string> fails)
    {
        var tmp = Directory.CreateTempSubdirectory("lsp-screens-").FullName;
        try
        {
            using var fake = new ProgramPlayer(Path.Combine(tmp, "p.sock"))
            {
                Outputs = """[{"name":"VIRTUAL-1","group":"all","enabled":true},{"name":"VIRTUAL-2","group":"all","enabled":true}]""",
            };
            var client = new LiascapePlayerClient(fake.Path) { AutoSpawn = false };
            LiascapePlayerClient.Shared = client;
            client.TryCall("hello", null);
            string id = "";
            LiascapePlayerScreens.SyncNow(client, reconcile: false);
            ScreensService.Update(f =>
            {
                var s = f.Screens.First(x => x.Connector == "VIRTUAL-2");
                s.Follow = false;
                id = s.Id;
            });
            fake.Refuse.Add("set:out:VIRTUAL-2.group");
            fake.Clear();
            LiascapePlayerScreens.SyncNow(client, reconcile: false);
            if (fake.Sets("out:VIRTUAL-2.group").Count != 1) fails.Add("screen sync: the own screen's group was never asked for — proved nothing");
            if (LiascapePlayerScreens.GroupOf("VIRTUAL-2") != "all")
                fails.Add($"screen sync: a refused group reads as {LiascapePlayerScreens.GroupOf("VIRTUAL-2")} — the player still has it in \"all\"");
            fake.Refuse.Clear(); fake.Clear();
            LiascapePlayerScreens.SyncIfNew(client); // the next switch
            if (!fake.Sets("out:VIRTUAL-2.group").SequenceEqual([id])) fails.Add("screen sync: a refused group isn't asked for again at the next switch");
            if (LiascapePlayerScreens.GroupOf("VIRTUAL-2") != id) fails.Add("screen sync: the group taken the second time isn't known");
            fake.Clear();
            LiascapePlayerScreens.SyncIfNew(client);
            if (fake.Log().Count > 0) fails.Add("screen sync: asked again once everything was taken");
            // wallpapers that keep switching while the view is read: the caller (the ordered worker, in a sync) is let go, no
            // view from before a switch goes out, and the change still reaches the pages once it can
            var sent = new System.Collections.Concurrent.ConcurrentQueue<ScreensView>();
            bool switching = true;
            fake.BeforeAnswer = cmd => { if (cmd == "get" && Volatile.Read(ref switching)) PlayerHelper.AnnounceWallpaper("/other.mp4"); };
            ScreensService.Update(f => f.Screens.First(s => s.Id == id).Name = "Renamed");
            LiascapePlayerScreens.OnChanged = sent.Enqueue;
            var announce = Task.Run(LiascapePlayerScreens.Announce);
            if (!announce.Wait(3000)) fails.Add("screens' view: still read over and over after 3 s of switches, its caller held");
            Thread.Sleep(500); // its next try, in the switches too
            if (sent.Any()) fails.Add("screens' view: one read across a switch was sent");
            Volatile.Write(ref switching, false);
            announce.Wait(3000);
            for (var sw = Stopwatch.StartNew(); sent.IsEmpty && sw.ElapsedMilliseconds < 3000;) Thread.Sleep(5);
            if (!sent.Any(v => v.Screens.Any(s => s.Name == "Renamed"))) fails.Add("screens' view: the change never reached the pages once the switches were over");
        }
        finally
        {
            LiascapePlayerScreens.OnChanged = null;
            LiascapePlayerMedia.Drain().Wait(5000);
            LiascapePlayerClient.ResetShared();
            try { Directory.Delete(tmp, true); } catch { }
        }
    }

    // ---- what a cut that started says it shows (LiascapePlayerMedia._cutting) is over with the next start and with the player --
    private static void CutWindowAssertions(List<string> fails)
    {
        var tmp = Directory.CreateTempSubdirectory("lsp-cut-").FullName;
        ProgramPlayer? back = null;
        try
        {
            using var fake = new ProgramPlayer(Path.Combine(tmp, "p.sock"));
            var client = new LiascapePlayerClient(fake.Path) { AutoSpawn = false };
            LiascapePlayerClient.Shared = client;
            LiascapePlayerMedia.Hook();
            client.TryCall("hello", null);
            void Start(string corr, string effect, string b)
            {
                using var e = JsonDocument.Parse($$$"""{"corr":"{{{corr}}}","effect_id":{{{effect}}},"b":{"path":"{{{b}}}"}}""");
                LiascapePlayerMedia.OnEvent("transition.started", e.RootElement.Clone());
            }
            Start("tr-cut1", "null", "/c.mp4");
            if (LiascapePlayerMedia.CurrentPath() != "/c.mp4") fails.Add("cut: its B isn't what shows — proved nothing");
            Start("tr-fx", "\"fade\"", "/d.mp4");
            if (LiascapePlayerMedia.CurrentPath() is string old) fails.Add($"cut: an effect started after it, All still shows {old}, want the player's own answer (nothing)");
            var sw = Stopwatch.StartNew();
            Start("tr-cut2", "null", "/c.mp4");
            fake.Gone(crash: true);
            back = new ProgramPlayer(fake.Path, before: fake);
            client.TryCall("hello", null);
            var shows = LiascapePlayerMedia.CurrentPath();
            if (client.Generation < 2 || sw.ElapsedMilliseconds > 900) fails.Add($"cut: no restart in time (process {client.Generation}, {sw.ElapsedMilliseconds} ms) — proved nothing");
            if (shows != null) fails.Add($"cut: the player restarted, All still shows {shows}, want the new player's own answer (nothing)");
        }
        finally
        {
            LiascapePlayerMedia.Drain().Wait(5000);
            LiascapePlayerClient.ResetShared();
            back?.Dispose();
            try { Directory.Delete(tmp, true); } catch { }
        }
    }

    // ---- two reads of the player's `keep`: the one it answered last counts (PlayerProgram._holdRead). The first is a Sync, whose
    // long list of items (read after its `state`, which has no hold) keeps it busy until the second is through
    private static void HoldReadAssertions(List<string> fails)
    {
        var tmp = Directory.CreateTempSubdirectory("lsp-hold-").FullName;
        try
        {
            using var fake = new ProgramPlayer(Path.Combine(tmp, "p.sock"));
            fake.Holds("name:A", Enumerable.Range(0, 100_000).Select(i => $"/a/long/enough/folder/{i}.mp4").ToArray());
            LiascapePlayerClient.Shared = new LiascapePlayerClient(fake.Path) { AutoSpawn = false };
            PlayerProgram.All.Sync();
            LiascapePlayerMedia.Drain().Wait(5000);
            if (PlayerProgram.All.Looping) fails.Add("hold reads: held before anything set it — proved nothing");
            Task? second = null;
            fake.BeforeAnswer = cmd =>
            {
                if (cmd != "get" || second != null) return;
                fake.Held(true); // another process, after the Sync's `state`
                second = Task.Run(PlayerProgram.All.ReadHold);
                Thread.Sleep(50);
            };
            PlayerProgram.All.Sync();
            if (second?.Wait(5000) != true) fails.Add("hold reads: the second read never ended — proved nothing");
            if (!PlayerProgram.All.Looping) fails.Add("hold reads: an older read of the hold replaced a newer one");
        }
        finally
        {
            LiascapePlayerMedia.Drain().Wait(5000);
            LiascapePlayerClient.ResetShared();
            try { Directory.Delete(tmp, true); } catch { }
        }
    }

    // ---- a screen unplugged and back before the backend looks: the same outputs, yet it gets what a slow replug gives ------
    private static void ScreenBackAssertions(List<string> fails)
    {
        var tmp = Directory.CreateTempSubdirectory("lsp-back-").FullName;
        try
        {
            using var fake = new ProgramPlayer(Path.Combine(tmp, "p.sock"))
            {
                Outputs = """[{"name":"VIRTUAL-1","group":"all","enabled":true},{"name":"VIRTUAL-2","group":"s2","enabled":true}]""",
                Shows = new() { ["VIRTUAL-1"] = "/a.mp4" },
            };
            ScreensService.Update(f =>
            {
                f.NextId = 3;
                f.Screens = [new() { Id = "s1", Name = "Left", Connector = "VIRTUAL-1" }, new() { Id = "s2", Name = "Right", Connector = "VIRTUAL-2", Follow = false }];
            });
            LiascapePlayerMedia.ForgetIntent(); LiascapePlayerMedia.ForgetScreenIntent(null);
            LiascapePlayerClient.ResetShared();
            var client = LiascapePlayerClient.Shared = new LiascapePlayerClient(fake.Path) { AutoSpawn = false };
            LiascapePlayerMedia.Hook();
            client.TryCall("hello", null);
            client.StartEvents();
            if (!client.WaitSubscribed(3000)) fails.Add("a screen back: no events, proved nothing");
            LiascapePlayerMedia.Drain().Wait(5000);
            LiascapePlayerScreens.SyncNow(client, reconcile: false);
            LiascapePlayerMedia.Switch("/b.mp4", new AppSettings(), null, "s2");
            if (fake.Shows.GetValueOrDefault("VIRTUAL-2") != "/b.mp4") fails.Add("a screen back: b never went on VIRTUAL-2, proved nothing");
            void Back(string what, params string[] want)
            {
                fake.Clear();
                int upTo = LiascapePlayerMedia.EventOutcomes + 1;
                fake.Push("""{"event":"output.removed","output":"out:VIRTUAL-2"}""");
                fake.Push("""{"event":"output.added","output":"out:VIRTUAL-2"}""");
                fake.Push("""{"event":"transition.handoff","corr":"tr-mark"}"""); // counted once the two are handled
                for (var sw = Stopwatch.StartNew(); LiascapePlayerMedia.EventOutcomes < upTo && sw.ElapsedMilliseconds < 5000;) Thread.Sleep(5);
                if (LiascapePlayerMedia.EventOutcomes < upTo) fails.Add($"a screen back, {what}: the events never reached the adapter, proved nothing");
                for (int i = 0; i < 3; i++) LiascapePlayerMedia.Drain().Wait(5000);
                var got = fake.Log().Where(x => x.Cmd == "transition").Select(x =>
                {
                    using var req = JsonDocument.Parse(x.Value);
                    return $"{req.RootElement.GetProperty("outputs").GetString()} → {req.RootElement.GetProperty("to").GetProperty("path").GetString()}";
                }).ToList();
                if (!got.SequenceEqual(want)) fails.Add($"a screen back, {what}: switched [{string.Join(", ", got)}], want [{string.Join(", ", want)}]");
                if (fake.Sets("lay:*:main.fit").Count == 0) fails.Add($"a screen back, {what}: its fit isn't set again");
            }
            Back("its wallpaper there all along");
            fake.Shows.Remove("VIRTUAL-2");
            Back("blank", "outs:s2 → /b.mp4");
            Back("once it is there again");
            fake.Clear();
            LiascapePlayerScreens.SyncNow(client);
            if (fake.Sets("lay:*:main.fit").Count > 0) fails.Add("a screen back: a later look counts it again");
        }
        finally
        {
            LiascapePlayerMedia.Drain().Wait(5000);
            LiascapePlayerMedia.ForgetIntent(); LiascapePlayerMedia.ForgetScreenIntent(null);
            LiascapePlayerClient.ResetShared();
            File.Delete(ScreensService.FilePath);
            try { Directory.Delete(tmp, true); } catch { }
        }
    }

    // ---- the scene frame rates go out with every sync, only what the player has otherwise ---------------------------------
    private static void SceneFpsSyncAssertions(List<string> fails)
    {
        var tmp = Directory.CreateTempSubdirectory("lsp-scenefps-").FullName;
        int global = SettingsService.Load().SceneFps;
        try
        {
            using var fake = new ProgramPlayer(Path.Combine(tmp, "p.sock"))
            { Outputs = """[{"name":"VIRTUAL-1","group":"all","enabled":true},{"name":"VIRTUAL-2","group":"all","enabled":true}]""" };
            var client = new LiascapePlayerClient(fake.Path) { AutoSpawn = false };
            LiascapePlayerClient.Shared = client;
            client.TryCall("hello", null);
            void Has(string a, string b) => fake.Graph = $$$"""{"out:VIRTUAL-1":{"scene_fps":{{{a}}}},"out:VIRTUAL-2":{"scene_fps":{{{b}}}}}""";
            void Is(string what, string want)
            {
                var got = string.Join(" ", fake.Log().Where(x => x.Cmd == "set" && x.Path.EndsWith(".scene_fps")).Select(x => x.Path["out:".Length..^".scene_fps".Length].Replace("VIRTUAL-", "") + "=" + x.Value));
                if (got != want) fails.Add($"scene frame rate, {what}: sent [{got}], want [{want}]");
                fake.Clear();
            }
            void Own(int? v) => ScreensService.Update(f => f.Screens.First(s => s.Connector == "VIRTUAL-2").SceneFps = v);
            SettingsService.Update(s => s.SceneFps = 30);
            Has("15.0", "15.0"); fake.Clear();
            LiascapePlayerScreens.SyncNow(client, reconcile: false);
            Is("a new player at its own default", "1=30 2=30");
            Has("30.0", "30.0"); Own(60);
            LiascapePlayerScreens.SyncNow(client);
            Is("VIRTUAL-2 set to 60", "2=60");
            Has("30.0", "60.0");
            LiascapePlayerScreens.SyncNow(client);
            Is("as the player has it", "");
            SettingsService.Update(s => s.SceneFps = 24);
            LiascapePlayerMedia.QueueSceneFps(); LiascapePlayerMedia.Drain().Wait(5000);
            Is("the global changed: the screen with its own keeps it", "1=24");
            fake.Refuse.Add("set:out:VIRTUAL-1.scene_fps");
            LiascapePlayerMedia.QueueSceneFps(); LiascapePlayerMedia.Drain().Wait(5000);
            fake.Refuse.Clear(); fake.Clear();
            LiascapePlayerScreens.SyncIfNew(client); // the next switch
            Is("not taken: asked for again at the next switch", "1=24");
            File.WriteAllText(ScreensService.FilePath, "{");
            LiascapePlayerMedia.QueueSceneFps(); LiascapePlayerMedia.Drain().Wait(5000);
            Is("an unreadable screens.json: the global everywhere", "1=24 2=24");
            LiascapePlayerScreens.SyncNow(client); // all taken: nothing left to ask for
            fake.Refuse.Add("set:out:VIRTUAL-1.scene_fps");
            LiascapePlayerScreens.SyncNow(client);
            fake.Refuse.Clear(); fake.Clear();
            LiascapePlayerScreens.SyncIfNew(client);
            Is("an unreadable screens.json, not taken: asked for again at the next switch", "1=24 2=24");
        }
        finally
        {
            LiascapePlayerMedia.Drain().Wait(5000);
            LiascapePlayerClient.ResetShared();
            File.Delete(ScreensService.FilePath);
            SettingsService.Update(s => s.SceneFps = global);
            try { Directory.Delete(tmp, true); } catch { }
        }
    }

    // ---- one picture across the screens: set in one request, or by the switch that changes who is in it, never both ----
    private static void ScreenLayoutAssertions(List<string> fails)
    {
        var tmp = Directory.CreateTempSubdirectory("lsp-layout-").FullName;
        string Outputs(string a, string b, string group = "all") =>
            $$"""[{"name":"VIRTUAL-1","group":"all","enabled":true,"x":0,"width":640,"height":360,"logical_width":640,"logical_height":360,"span":{{a}}},{"name":"VIRTUAL-2","group":"{{group}}","enabled":true,"x":640,"width":640,"height":360,"logical_width":640,"logical_height":360,"span":{{b}}}]""";
        const string A = "[0,0,640,360,1280,360]", B = "[640,0,640,360,1280,360]";
        try
        {
            using var fake = new ProgramPlayer(Path.Combine(tmp, "p.sock")) { Outputs = Outputs("null", "null") };
            var client = new LiascapePlayerClient(fake.Path) { AutoSpawn = false };
            LiascapePlayerClient.Shared = client;
            client.TryCall("hello", null);
            List<string> Spans() => fake.Log().Where(x => x.Cmd == "outputs.span").Select(x => x.Value).ToList();
            void Is(string what, List<string> got, params string[] want) { if (!got.SequenceEqual(want)) fails.Add($"layout, {what}: [{string.Join(" ", got)}], want [{string.Join(" ", want)}]"); }
            string Both(string a, string b) => "{\"spans\":{\"VIRTUAL-1\":" + a + ",\"VIRTUAL-2\":" + b + "}}";
            string id = "";
            ScreensService.Update(f => f.Screens.Clear());
            client.StartEvents(); client.WaitSubscribed(3000); // its subscription syncs the screens too: over before the first check
            LiascapePlayerMedia.Drain().Wait(5000);
            LiascapePlayerScreens.SyncNow(client, reconcile: false);
            Is("off", Spans());
            ScreensService.Update(f => { f.Span = true; f.SpanFit = "stretch"; id = f.Screens.First(s => s.Connector == "VIRTUAL-2").Id; });
            fake.Clear();
            LiascapePlayerScreens.SyncNow(client);
            Is("turned on: both parts in one request", Spans(), Both(A, B));
            Is("turned on: its fit on every layer", fake.Sets("lay:*:main.fit"), "stretch");
            fake.Outputs = Outputs(A, B); fake.Clear();
            LiascapePlayerScreens.SyncNow(client);
            Is("as the player has it: nothing", Spans());
            // an apply on VIRTUAL-2: the sync ahead of the switch leaves the layout to it
            ScreensService.Update(f => f.Screens.First(s => s.Id == id).Follow = false);
            fake.Clear();
            LiascapePlayerScreens.SyncNow(client, switchFollows: true);
            Is("one leaves, ahead of its switch: its group", fake.Sets("out:VIRTUAL-2.group"), id);
            Is("one leaves, ahead of its switch: no layout", Spans());
            Is("one leaves, ahead of its switch: no fit", fake.Log().Where(x => x.Path.EndsWith("main.fit")).Select(x => x.Path + "=" + x.Value).ToList());
            fake.Outputs = Outputs(A, B, id); fake.Clear();
            LiascapePlayerMedia.Switch("/b.mp4", new AppSettings(), null, id);
            var sent = fake.Log().Where(x => x.Cmd == "transition").Select(x => JsonDocument.Parse(x.Value).RootElement).ToList();
            if (sent.Count != 1 || sent[0].GetProperty("spans").GetRawText() != """{"VIRTUAL-1":null,"VIRTUAL-2":null}""" || sent[0].GetProperty("fit").GetString() != "fill")
                fails.Add($"layout, one leaves: its switch brings {string.Join(" ", sent.Select(x => x.GetRawText()))}, want both whole again and its own fit");
            Is("one leaves: nothing beside the switch", Spans());
            fake.Clear();
            LiascapePlayerScreens.SyncNow(client);
            Is("synced while that switch waits: left to it", Spans());
            fake.Transitions = "[]"; fake.Clear(); // it failed
            LiascapePlayerScreens.SyncNow(client);
            Is("the switch failed: set now", Spans(), Both("null", "null"));
            Is("the switch failed: each screen's own fit", fake.Sets("lay:*:main.fit"), "fill");
            // All again: a Play brings it as a switch does
            fake.Outputs = Outputs("null", "null", id);
            ScreensService.Update(f => f.Screens.First(s => s.Id == id).Follow = true);
            fake.Clear();
            LiascapePlayerScreens.SyncNow(client, switchFollows: true);
            Is("All again, ahead of its switch: the old picture stays for it", fake.Sets("out:VIRTUAL-2.group"), "all, switch_follows");
            fake.Outputs = Outputs("null", "null"); fake.Clear();
            var spec = LiascapePlayerProgram.BuildSpec(["/a.mp4", "/b.mp4"], new AppSettings(), null, shuffle: false, intervalSeconds: 30, advance: false, key: "name:T");
            LiascapePlayerProgram.Load(spec, "start", 0, keepPause: false).Wait(15_000);
            var play = fake.Log().Where(x => x.Cmd == "program.play").Select(x => JsonDocument.Parse(x.Value).RootElement).ToList();
            if (play.Count != 1 || !play[0].TryGetProperty("spans", out var ps) || "{\"spans\":" + ps.GetRawText() + "}" != Both(A, B) || play[0].GetProperty("fit").GetString() != "stretch")
                fails.Add($"layout, a Play on All: it brings {string.Join(" ", play.Select(x => x.GetRawText()))}, want both parts and their fit");
            Is("a Play on All: nothing beside it", Spans());
            // A cut has started before B shows: it fades A's sound out for 30 ms, its layout comes at its handoff. A sync in
            // between leaves the old picture alone, whatever the fits. `early`: its start is heard before its reply
            void Heard(string line)
            {
                int upTo = LiascapePlayerMedia.EventOutcomes + (line.Contains("handoff") ? 2 : 1);
                fake.Push(line);
                fake.Push("""{"event":"output.changed"}"""); // a sync
                fake.Push("""{"event":"transition.handoff","corr":"tr-mark"}"""); // counted once the two are handled
                for (var sw = Stopwatch.StartNew(); LiascapePlayerMedia.EventOutcomes < upTo;)
                {
                    if (sw.ElapsedMilliseconds > 5000) { fails.Add($"layout: {line} never reached the adapter, proved nothing"); break; }
                    Thread.Sleep(5);
                }
                LiascapePlayerMedia.Drain().Wait(5000);
            }
            List<string> FitSets() => fake.Log().Where(x => x.Cmd == "set" && x.Path.EndsWith("main.fit")).Select(x => x.Path + "=" + x.Value).Order(StringComparer.Ordinal).ToList();
            void Switches(string what, string target, string scale, string? effect, bool early, (string A, string B) before, (string A, string B) after, params string[] fits)
            {
                string group = target, corr = ProgramPlayer.NextCorr, fx = JsonSerializer.Serialize(effect);
                fake.Transitions = "[]"; fake.Outputs = Outputs(before.A, before.B, group == "all" ? id : "all");
                ScreensService.Update(f => f.Screens.First(s => s.Id == id).Follow = group == "all");
                LiascapePlayerScreens.SyncNow(client, reconcile: false, switchFollows: true);
                fake.Outputs = Outputs(before.A, before.B, group); fake.Clear();
                string started = $$"""{"event":"transition.started","corr":"{{corr}}","effect_id":{{fx}},"b":{"path":"/c.mp4"} }""";
                Task? first = null;
                if (early)
                {
                    fake.DelayMs["transition"] = 300;
                    first = Task.Run(() =>
                    {
                        for (var sw = Stopwatch.StartNew(); !fake.Log().Any(x => x.Cmd == "transition") && sw.ElapsedMilliseconds < 5000;) Thread.Sleep(5);
                        fake.Push(started);
                    });
                }
                LiascapePlayerMedia.Switch("/c.mp4", new AppSettings { VideoScale = scale }, null, target);
                first?.Wait(5000); fake.DelayMs.Remove("transition");
                if (effect != null) fake.Outputs = Outputs(after.A, after.B, group); // an effect lies in it from its start
                fake.Transitions = $$"""[{"corr":"{{corr}}","phase":"running"}]""";
                Heard(started);
                Is($"{what}: started, nothing set beside it", Spans());
                if (effect == null)
                {
                    Is($"{what}: started, no fit set", FitSets());
                    // the player's `cur:` has no B before the swap: an answer that said so would take B off every page
                    if (LiascapePlayerMedia.CurrentPath(target) is var on && on != "/c.mp4") fails.Add($"layout, {what}: started, {target} shows {on ?? "nothing"}, want the B every page was told");
                    fake.Outputs = Outputs(after.A, after.B, group);
                    fake.Transitions = $$"""[{"corr":"{{corr}}","phase":"handoff"}]"""; fake.Clear();
                    Heard($$"""{"event":"transition.handoff","corr":"{{corr}}"}""");
                    Is($"{what}: B shows, nothing set again", Spans());
                    if (LiascapePlayerMedia.CurrentPath(target) is string still) fails.Add($"layout, {what}: over, {target} still shows {still}, want the player's own answer (nothing)");
                }
                Is($"{what}: B shows, the fits", FitSets(), fits);
            }
            (string, string) whole = ("null", "null"), halves = (A, B);
            foreach (var (scale, spanFit, own, early) in new (string, string?, string?, bool)[]
                { ("fill", "stretch", null, false), ("fit", "stretch", null, true), ("fit", null, "fill", false), ("fill", null, "fit", true) })
            {
                SettingsService.Update(s => s.VideoScale = scale);
                ScreensService.Update(f => { f.SpanFit = spanFit; f.Screens.First(s => s.Id == id).Fit = own; });
                string what = $"a cut, {scale} everywhere, {spanFit ?? "no fit"} for one picture, {own ?? "none"} of its own";
                Switches(what + ", All takes it back", "all", scale, null, early, whole, halves, "lay:*:main.fit=" + (spanFit ?? scale));
                Switches(what + ", one leaves", id, scale, null, early, halves, whole,
                    own == null ? new[] { "lay:*:main.fit=" + scale } : new[] { "lay:VIRTUAL-1:main.fit=" + scale, "lay:VIRTUAL-2:main.fit=" + own });
            }
            // an effect: what is rearranged while it runs shows at once
            ScreensService.Update(f => { f.SpanFit = "stretch"; f.Screens.First(s => s.Id == id).Fit = null; });
            Switches("an effect, All takes it back", "all", "fill", "fade", false, whole, halves, "lay:*:main.fit=stretch");
            ScreensService.Update(f => { var s = f.Screens.First(x => x.Id == id); s.X = 0; s.Y = 360; s.Arranged = true; });
            fake.Clear();
            LiascapePlayerScreens.SyncNow(client);
            Is("rearranged while an effect runs: set now", Spans(), Both("[0,0,640,360,640,720]", "[0,360,640,360,640,720]"));
            // rearranged while a switch that takes VIRTUAL-2 back waits: every part goes to that switch, once, and the old
            // picture keeps its place and its fit
            fake.Transitions = "[]"; fake.Outputs = Outputs("null", "null", id);
            ScreensService.Update(f => f.Screens.First(s => s.Id == id).Follow = false);
            LiascapePlayerScreens.SyncNow(client, reconcile: false);
            ScreensService.Update(f => f.Screens.First(s => s.Id == id).Follow = true);
            LiascapePlayerScreens.SyncNow(client, reconcile: false, switchFollows: true);
            fake.Outputs = Outputs("null", "null");
            string waiting = ProgramPlayer.NextCorr;
            LiascapePlayerMedia.Switch("/d.mp4", new AppSettings(), null, "all");
            fake.SpanWith = waiting; fake.Clear();
            LiascapePlayerScreens.SyncNow(client, reconcile: false);
            Is("synced while it waits: left to it", Spans());
            ScreensService.Update(f => { var s = f.Screens.First(x => x.Id == id); s.X = 640; s.Y = 0; });
            LiascapePlayerScreens.SyncNow(client, reconcile: false);
            Is("rearranged while it waits: the switch gets every part", Spans(), Both(A, B));
            LiascapePlayerScreens.SyncNow(client, reconcile: false);
            Is("synced again: it has them", Spans(), Both(A, B));
            Is("rearranged while it waits: no fit set", FitSets());
            fake.SpanWith = "";
            // VIRTUAL-2 gets its own wallpaper while the halves are still to come with a switch, none laid: its switch says
            // both are whole, or the halves would show later. With none to come there is nothing to say
            ScreensService.Update(f => f.Screens.First(s => s.Id == id).Follow = false);
            LiascapePlayerScreens.SyncNow(client, reconcile: false, switchFollows: true);
            fake.Outputs = Outputs("null", "null", id);
            void Brings(string what, string path, string want)
            {
                fake.Clear();
                LiascapePlayerMedia.Switch(path, new AppSettings(), null, id);
                Is(what, fake.Log().Where(x => x.Cmd == "transition").Select(x => JsonDocument.Parse(x.Value).RootElement)
                    .Select(x => x.TryGetProperty("spans", out var sp) ? sp.GetRawText() : "none").ToList(), want);
            }
            LiascapePlayerMedia.ForgetLayouts(); // only the one that waits
            LiascapePlayerMedia.LayoutSent(waiting, new() { ["VIRTUAL-1"] = [0, 0, 640, 360, 1280, 360], ["VIRTUAL-2"] = [640, 0, 640, 360, 1280, 360] });
            Brings("one leaves while the halves are still to come", "/e.mp4", "{\"VIRTUAL-1\":null,\"VIRTUAL-2\":null}");
            LiascapePlayerMedia.ForgetLayouts();
            Brings("all whole and no halves to come", "/f.mp4", "none");
        }
        finally
        {
            LiascapePlayerMedia.Drain().Wait(5000);
            LiascapePlayerProgram.Forget();
            LiascapePlayerMedia.ForgetIntent();
            LiascapePlayerMedia.ForgetLayouts();
            SettingsService.Update(s => s.VideoScale = "fill");
            ScreensService.Update(f => { f.Span = false; f.SpanFit = null; f.Screens.Clear(); });
            LiascapePlayerClient.ResetShared();
            try { Directory.Delete(tmp, true); } catch { }
        }
    }

    // ---- next / previous / random on every screen: one that can't step doesn't keep the others from stepping ------------
    private static void StepEachAssertions(List<string> fails)
    {
        int ran = 0;
        string? why = null;
        try { Liascape.Web.ScreenOps.StepEach([() => throw new InvalidOperationException("nothing on All can play"), () => ran++]); }
        catch (InvalidOperationException e) { why = e.Message; }
        if (ran != 1) fails.Add("step on every screen: All's step threw and the screen of its own after it never stepped");
        if (why == null) fails.Add("step on every screen: All's step couldn't, and no one was told why");
    }

    private static void UnheardPlaySwitchAssertions(List<string> fails)
    {
        var tmp = Path.Combine("/tmp", $"lsp-unheard-{Environment.ProcessId}");
        Directory.CreateDirectory(tmp);
        var spec = LiascapePlayerProgram.BuildSpec([Path.Combine(tmp, "a.mp4"), Path.Combine(tmp, "b.mp4")], new AppSettings(), null,
            shuffle: false, intervalSeconds: 30, advance: false, key: "name:T");
        try
        {
            // unheard first: each fake's client counts its own Generation from 1, and a heard switch remembers its 1
            foreach (var heard in new[] { false, true })
            {
                using var fake = new PlayAnswerPlayer(Path.Combine(tmp, heard ? "h.sock" : "u.sock"), ackSubscribe: heard);
                var client = new LiascapePlayerClient(fake.Path) { AutoSpawn = false };
                LiascapePlayerClient.Shared = client;
                var load = LiascapePlayerProgram.Load(spec, "start", 0, keepPause: false);
                if (!load.Wait(15_000)) { fails.Add($"unheard switch: the Play's load never finished (subscription {(heard ? "acked" : "never acked")})"); continue; }
                if (load.Result != null) { fails.Add($"unheard switch: the Play's load failed — {load.Result} — proved nothing"); continue; }
                bool held = LiascapePlayerProgram.SwitchedOn(client.Generation);
                if (heard && !held) fails.Add("unheard switch: a Play's switch that went out heard doesn't hold the restart's announcement back — proved nothing");
                if (!heard && held) fails.Add("unheard switch: a Play's switch that went out before the event subscription held the restart's announcement back (its start is never heard: \"Starting\" would stay)");
                client.StopEvents();
            }
        }
        finally
        {
            LiascapePlayerClient.ResetShared();
            try { Directory.Delete(tmp, true); } catch { }
        }
    }

    // ---- playlist settings, lists and wallpaper settings saved while the player restarts (PlayerProgram.Reapply, Reconcile)
    // The saves are the app's own (AppOps); the player goes, they are saved, and a new process comes back with the rotation as
    // the old one had it. What it is sent is what those saves changed and nothing else: no switch, no verb.
    private enum App { Here, Reopened, Opening }
    private static void RestartedSettingsAssertions(List<string> fails)
    {
        var tmp = Path.Combine("/tmp", $"lsp-restarted-{Environment.ProcessId}");
        Directory.CreateDirectory(tmp);
        string a = Path.Combine(tmp, "a.mp4"), b = Path.Combine(tmp, "b.mp4"), c = Path.Combine(tmp, "c.mp4");
        var settingsWere = File.Exists(SettingsService.FilePath) ? File.ReadAllBytes(SettingsService.FilePath) : null;
        string[] order = ["key", "items", "defaults", "order", "mode", "interval_ms", "max_ms", "separate_scenes", "scenes_after_ms", "transition", "start_mode", "while_parked"];
        int n = 0;
        void Globals(Action<AppSettings> edit)
        {
            var was = SettingsService.Load();
            Liascape.Web.AppOps.ApplySettingsToRotations(was, SettingsService.Update(edit));
        }
        void Bar(string target, Action<CustomPlaylist> edit) => Liascape.Web.AppOps.EditPlaylistState(target, _ =>
        {
            var p = PlaylistService.LoadState(target)!;
            edit(p);
            return p;
        });
        // the props of `defaults` that differ between two players
        string Differ(ProgramPlayer was, ProgramPlayer now)
        {
            using var x = JsonDocument.Parse(was.Prop("defaults")); using var y = JsonDocument.Parse(now.Prop("defaults"));
            var names = x.RootElement.EnumerateObject().Concat(y.RootElement.EnumerateObject()).Select(p => p.Name).Distinct().Order(StringComparer.Ordinal);
            return string.Join(",", names.Where(k => !(x.RootElement.TryGetProperty(k, out var u) && y.RootElement.TryGetProperty(k, out var v) && LiascapePlayerMedia.JsonSame(u, v))));
        }
        string Items(params string[] paths) => "items=" + string.Join("+", paths.Select(Path.GetFileName));
        // the rotation of `target` loaded from its bar (`own`: with its own values, 45 s; `plays` / `key`: another list or
        // playlist than the bar's; `muted`: by the user, `screenMuted`: s2 in its own settings), by this backend (Here), by an
        // app before it that this one saw play (Reopened), or before this one opened while the player was away (Opening). `restart`: null = the player stays, else whether it crashed (its
        // socket file stays). `want`: the props sent after `save`, in `order`, each with its value
        // `taken`: edits the player takes before it goes (handed what waits for them)
        // `name`: the bar's saved playlist. `late`: the new player is up before the save, not asked anything yet. `twice`: it took
        // the save, then crashed before it wrote it down. `wide`: what is sent of the player-wide settings (null: not judged)
        // `closed`: the app that took the save closes before the player is back, the next one meets it (its files are the app's)
        void Case(string what, string target, bool own, App app, bool? restart, Action save, string want, string[]? plays = null, string? key = null, bool muted = false, bool screenMuted = false,
            string name = "", bool late = false, bool twice = false, string? wide = null, Action<Action>? taken = null, bool closed = false)
        {
            SettingsService.Update(s =>
            {
                s.GlobalIntervalSeconds = 30; s.GlobalSwitchWhenVideoEnds = false; s.GlobalMaxPlaySeconds = 0; s.GlobalSeparateSceneTiming = true;
                s.GlobalSwitchScenesAfterSeconds = 1800; s.GlobalPlaylistStart = "start_over"; s.RotateWhileParked = true;
                s.GlobalTransitionEnabled = true; s.GlobalTransitionEffectIds = ["fade"]; s.GlobalTransitionDurationMs = 300; s.TransitionMethod = "reveal";
                s.Volume = 80; s.LastSession = null; s.PauseWhenCovered = "maximized"; s.AutoThrottleScenes = true;
            });
            // the player's own settings as they are now, in its `state`
            var wideHeld = LiascapePlayerMedia.GpuProps(SettingsService.Load()).ToDictionary(p => p.prop, p => p.value);
            wideHeld["pause_when_covered"] = "maximized";
            var graph = JsonSerializer.Serialize(new Dictionary<string, object> { ["player"] = wideHeld });
            ScreensService.Update(f =>
            {
                f.NextId = 3;
                f.Screens = [new() { Id = "s1", Name = "Left", Connector = "VIRTUAL-1" }, new() { Id = "s2", Name = "Right", Connector = "VIRTUAL-2", Follow = false, Volume = 20, Muted = screenMuted }];
            });
            PlaylistService.UpdateState(target, _ => new CustomPlaylist
            {
                VideoPaths = [a, b], Name = name,
                Settings = own ? new() { OverrideGlobalSettings = true, IntervalSeconds = 45, SwitchWhenVideoEnds = false } : new(),
            });
            var prog = PlayerProgram.For(target);
            LiascapePlayerMedia.ForgetIntent(); LiascapePlayerMedia.ForgetScreenIntent(null); // an earlier check's wallpaper isn't put back on this player
            var sock = Path.Combine(tmp, $"{++n}.sock");
            const string outputs = """[{"name":"VIRTUAL-1","group":"all","enabled":true},{"name":"VIRTUAL-2","group":"s2","enabled":true}]""";
            using var player = new ProgramPlayer(sock, prog.Id) { Outputs = outputs };
            ProgramPlayer? next = null;
            void Settle() { for (int i = 0; i < 4; i++) if (!LiascapePlayerMedia.Drain().Wait(8000)) fails.Add($"saved in a restart: {what}: the queue never drained"); }
            void NewApp()
            {
                LiascapePlayerClient.ResetShared();
                prog.Forget();
                LiascapePlayerClient.Shared = new LiascapePlayerClient(sock) { AutoSpawn = false };
                LiascapePlayerMedia.Hook();
            }
            bool Met(int gen)
            {
                for (int i = 0; i < 3 && LiascapePlayerClient.Shared.Generation == gen; i++)
                    LiascapePlayerClient.Shared.TryCall("hello", null, 2000); // any request meets it
                if (LiascapePlayerClient.Shared.Generation != gen) return true;
                fails.Add($"saved in a restart: {what}: the new player was never met, proved nothing");
                return false;
            }
            try
            {
                NewApp();
                LiascapePlayerScreens.Sync().Wait(8000); // the screens first: their own values are in what it loads
                if (!LiascapePlayerScreens.Connected.ContainsKey("s2")) { fails.Add($"saved in a restart: {what}: the screens weren't seen, proved nothing"); return; }
                if (muted) PlayerHelper.SetUserMute(true); // before the Play
                var spec = LiascapePlayerProgram.BuildSpec(plays ?? [a, b], SettingsService.Load(), PlaylistService.LoadState(target)!.Settings, shuffle: false,
                    intervalSeconds: own ? 45 : 30, advance: false, key: key ?? LiascapePlayerProgram.KeyOf(name, target), target: target);
                var load = prog.Load(spec, "start", 0, keepPause: true);
                if (!load.Wait(15_000) || load.Result != null) { fails.Add($"saved in a restart: {what}: the rotation didn't load"); return; }
                Settle();
                if (app == App.Reopened)
                {
                    NewApp();
                    if (!prog.IsActive) { fails.Add($"saved in a restart: {what}: the new backend doesn't see the rotation, proved nothing"); return; }
                }
                Settle();
                if (taken != null)
                {
                    var had = player.Prop("items");
                    taken(Settle);
                    if (player.Prop("items") == had) { fails.Add($"saved in a restart: {what}: the player never took the first edits, proved nothing"); return; }
                }
                player.Clear();
                if (restart is bool crash)
                {
                    player.Gone(crash);
                    if (app == App.Opening) { NewApp(); LiascapePlayerProgram.Startup(); } // as `serve` does; nobody answers
                    int gen = LiascapePlayerClient.Shared.Generation;
                    if (late) next = new ProgramPlayer(sock, prog.Id, player) { Outputs = outputs, Graph = graph };
                    save();
                    Settle();
                    if (player.Log().Any(x => x.Cmd == "set" && x.Path.StartsWith(prog.Id + ".", StringComparison.Ordinal))) fails.Add($"saved in a restart: {what}: the old player still took it, proved nothing");
                    if (closed)
                    {
                        var missed = Path.Combine(AppDirs.Data, "playlist-missed.json");
                        var kept = File.Exists(missed) ? File.ReadAllBytes(missed) : null;
                        NewApp(); // forgets as a stop does, the file too
                        if (kept != null) File.WriteAllBytes(missed, kept);
                        LiascapePlayerProgram.Startup();
                        gen = LiascapePlayerClient.Shared.Generation;
                    }
                    next ??= new ProgramPlayer(sock, prog.Id, player) { Outputs = outputs, Graph = graph };
                    if (!Met(gen)) return;
                    if (twice)
                    {
                        Settle();
                        if (next.Prop("items") == player.Prop("items")) { fails.Add($"saved in a restart: {what}: the first new player never took it, proved nothing"); return; }
                        gen = LiascapePlayerClient.Shared.Generation;
                        next.Gone(crash: true);
                        next = new ProgramPlayer(sock, prog.Id, next, snapshot: player) { Outputs = outputs, Graph = graph };
                        if (!Met(gen)) return;
                    }
                }
                else save();
                Settle();
                var log = (next ?? player).Log();
                var sent = log.Where(x => x.Cmd == "set" && x.Path.StartsWith(prog.Id + ".", StringComparison.Ordinal)).Select(x => x.Path[(prog.Id.Length + 1)..]).ToHashSet();
                string Value(string p)
                {
                    if (p == "defaults") return next == null ? "defaults" : $"defaults({Differ(player, next)})";
                    if (p != "items") return $"{p}={(next ?? player).Prop(p).Replace("\"", "")}";
                    using var d = JsonDocument.Parse((next ?? player).Prop(p));
                    return Items(d.RootElement.EnumerateArray().Select(i => i.GetProperty("path").GetString()!).ToArray());
                }
                var got = string.Join(" ", sent.OrderBy(p => Array.IndexOf(order, p)).Select(Value));
                if (got != want) fails.Add($"saved in a restart: {what}: the player was sent `{got}`, want `{want}`");
                var verbs = log.Where(x => x.Cmd is "create" or "destroy" or "transition" or "stop" || (x.Cmd.StartsWith("program.", StringComparison.Ordinal)
                    && !x.Value.Contains("\"moves\""))).Select(x => x.Cmd).ToList(); // the log of moves only renames
                var wideSent = string.Join(" ", log.Where(x => x.Cmd == "set" && x.Path.StartsWith("player.", StringComparison.Ordinal) && wideHeld.ContainsKey(x.Path["player.".Length..]))
                    .Select(x => x.Path["player.".Length..] + "=" + x.Value).Order(StringComparer.Ordinal));
                if (wide != null && wideSent != wide) fails.Add($"saved in a restart: {what}: of the player's settings `{wideSent}` sent, want `{wide}`");
                if (log.Any(x => x.Cmd == "set" && x.Path == "player.paused")) verbs.Add("player.paused set");
                if (verbs.Count > 0) fails.Add($"saved in a restart: {what}: the rotation was disturbed ({string.Join(", ", verbs)})");
            }
            finally
            {
                LiascapePlayerProgram.Serving = false;
                if (PlayerHelper.IsMuted) { PlayerHelper.SetUserMute(false); PlayerHelper.SetMute(false); Settle(); }
                LiascapePlayerClient.ResetShared();
                prog.Forget();
                next?.Dispose();
                File.Delete(PlaylistMoves.FilePath);
            }
        }
        try
        {
            foreach (var app in Enum.GetValues<App>())
                foreach (var crash in new[] { false, true })
                {
                    string how = $"{(crash ? "a crash" : "an upgrade")} × {app}";
                    Case($"nothing × {how}", "all", false, app, crash, () => { }, "");
                    Case($"\"Switch every\" twice × {how}", "all", false, app, crash, () =>
                    {
                        Globals(s => s.GlobalIntervalSeconds = 40);
                        Globals(s => s.GlobalIntervalSeconds = 50);
                    }, "interval_ms=50000");
                    Case($"changed and changed back × {how}", "all", false, app, crash, () =>
                    {
                        Globals(s => s.GlobalIntervalSeconds = 40);
                        Globals(s => s.GlobalIntervalSeconds = 30);
                    }, "");
                    Case($"every global × {how}", "all", false, app, crash, () => Globals(s =>
                    {
                        s.GlobalSwitchWhenVideoEnds = true; s.GlobalIntervalSeconds = 40; s.GlobalMaxPlaySeconds = 600; s.GlobalSeparateSceneTiming = false;
                        s.GlobalSwitchScenesAfterSeconds = 90; s.GlobalPlaylistStart = "resume"; s.RotateWhileParked = false; s.GlobalTransitionEnabled = false;
                    }), "mode=on_end interval_ms=40000 max_ms=600000 separate_scenes=false scenes_after_ms=90000 "
                        + "transition={enabled:false,effects:[fade],shuffle:" + (new AppSettings().GlobalTransitionShuffle ? "true" : "false")
                        + ",duration_ms:300,duration_max_ms:" + new AppSettings().GlobalTransitionDurationMaxMs + ",method:reveal} start_mode=resume while_parked=hold");
                    // a screen's own playlist with its own values: its own save, never the globals'
                    Case($"a screen's own values × {how}", "s2", true, app, crash, () =>
                    {
                        Globals(s => s.GlobalIntervalSeconds = 99);
                        Bar("s2", p => { p.Settings.IntervalSeconds = 70; p.Settings.Order = PlaylistOrder.Shuffle; });
                    }, "order=shuffle interval_ms=70000");
                    // the list, twice; and there and back
                    Case($"the list × {how}", "all", false, app, crash, () =>
                    {
                        Bar("all", p => p.VideoPaths = [c]);
                        Bar("all", p => p.VideoPaths = [b, c]);
                    }, Items(b, c));
                    Case($"the list and back × {how}", "all", false, app, crash, () =>
                    {
                        Bar("all", p => p.VideoPaths = [c]);
                        Bar("all", p => p.VideoPaths = [a, b]);
                    }, "");
                    Case($"the list emptied × {how}", "all", false, app, crash, () => Bar("all", p => p.VideoPaths = []), "");
                    // what the next wallpapers start with: the volume; a screen with its own keeps it
                    void Volume() { SettingsService.Update(s => s.Volume = 40); LiascapePlayerMedia.ApplyEffective(); }
                    Case($"the volume × {how}", "all", false, app, crash, Volume, "defaults(gain.user)");
                    Case($"the volume, a screen with its own × {how}", "s2", true, app, crash, Volume, "");
                    // …and the user's mute, both ways; a screen's own mute stays in its own slot (gain.screen)
                    void Mute() => PlayerHelper.SetUserMute(true);
                    void Unmute() => PlayerHelper.SetUserMute(false);
                    Case($"a mute × {how}", "all", false, app, crash, Mute, "defaults(gain.mute)");
                    Case($"an unmute × {how}", "all", false, app, crash, Unmute, "defaults(gain.mute)", muted: true);
                    Case($"a mute and back × {how}", "all", false, app, crash, () => { Mute(); Unmute(); }, "");
                    Case($"nothing, muted × {how}", "all", false, app, crash, () => { }, "", muted: true);
                    Case($"a mute, a screen muted by itself × {how}", "s2", true, app, crash, Mute, "defaults(gain.mute)", screenMuted: true);
                    Case($"an unmute, a screen muted by itself × {how}", "s2", true, app, crash, Unmute, "defaults(gain.mute)", muted: true, screenMuted: true);
                    if (app == App.Here) continue; // its own Play's rotation takes the auto-mute with the rest (ReapplyNow)
                    // the app's own auto-mute meanwhile is never sent as the user's, nor lifted by an unmute
                    void Auto() => PlayerHelper.SetMute(true);
                    Case($"an auto-mute × {how}", "all", false, app, crash, Auto, "");
                    Case($"an auto-mute and a mute × {how}", "all", false, app, crash, () => { Auto(); Mute(); }, "defaults(gain.mute)");
                    Case($"an auto-mute and an unmute × {how}", "all", false, app, crash, () => { Auto(); Unmute(); }, "", muted: true);
                }
            // a rotation that isn't the bar's as it was edited from: another list under its key (a session replayed), its list as
            // another playlist's. Its items are its own; what every playlist takes it takes
            foreach (var app in new[] { App.Reopened, App.Opening })
                foreach (var (what, plays, key) in new (string, string[], string?)[] { ("another list", [a, c], null), ("another playlist", [a, b], "name:Other") })
                    Case($"the bar edited, {what} plays × {app}", "all", false, app, false, () =>
                    {
                        Bar("all", p => p.VideoPaths = [b, c]);
                        Globals(s => s.GlobalIntervalSeconds = 40);
                    }, "interval_ms=40000", plays, key);
            // the app that took the edit closed too: the next one gives it to the rotation it was made on, and to no other
            foreach (var app in Enum.GetValues<App>())
                foreach (var crash in new[] { false, true })
                {
                    string how = $"the app closed × {(crash ? "a crash" : "an upgrade")} × {app}";
                    foreach (var target in new[] { "all", "s2" })
                        Case($"the list on {target}, {how}", target, target == "s2", app, crash, () =>
                        {
                            Bar(target, p => p.VideoPaths = [c]);
                            Bar(target, p => p.VideoPaths = [b, c]);
                        }, Items(b, c), closed: true);
                    Case($"the list emptied, {how}", "all", false, app, crash, () => Bar("all", p => p.VideoPaths = []), "", closed: true);
                    foreach (var (what, plays, key) in new (string, string[], string?)[] { ("another list", [a, c], null), ("another playlist", [a, b], "name:Other") })
                        Case($"the bar edited, {what} plays, {how}", "all", false, app, crash, () => Bar("all", p => p.VideoPaths = [b, c]), "", plays, key, closed: true);
                }
            // the new player is up, nobody asked it anything yet: the edit is still its
            Case("the list, just before the player is met", "all", false, App.Opening, false, () => Bar("all", p => p.VideoPaths = [b, c]), Items(b, c), late: true);
            foreach (var app in new[] { App.Reopened, App.Opening })
                Case($"the list, the player crashed again before it wrote it down × {app}", "all", false, app, false, () => Bar("all", p => p.VideoPaths = [b, c]), Items(b, c), twice: true);
            // edits the player took, then more while it is away than are remembered: it comes back with the last one it took
            foreach (var took in new[] { 1, 20 })
                foreach (var crash in new[] { false, true })
                    Case($"the list, {took} edit(s) taken, then 20 × {(crash ? "a crash" : "an upgrade")}", "all", false, App.Reopened, crash, () =>
                    {
                        for (int i = 0; i < 20; i++) Bar("all", p => p.VideoPaths = [a, Path.Combine(tmp, $"away{i}.mp4")]);
                        Bar("all", p => p.VideoPaths = [b, c]);
                    }, Items(b, c), taken: settle =>
                    {
                        for (int i = 0; i < took; i++) { Bar("all", p => p.VideoPaths = [b, Path.Combine(tmp, $"took{i}.mp4")]); settle(); }
                    });
            // the list edited and its saved playlist deleted: the rotation's key left the name, it is still this bar's
            foreach (var app in Enum.GetValues<App>()) // a name each: a bar under a deleted playlist's has none
                Case($"the list edited, its playlist deleted × {app}", "all", false, app, false, () =>
                {
                    PlaylistService.Save($"P{app}", new CustomPlaylist { VideoPaths = [a, b], Name = $"P{app}" });
                    Bar("all", p => p.VideoPaths = [b, c]);
                    if (Liascape.Web.AppOps.DeletePlaylist($"P{app}") == null) fails.Add($"saved in a restart: its playlist deleted × {app}: nothing deleted, proved nothing");
                }, "key=bar " + Items(b, c), name: $"P{app}");
            // the player-wide settings, at the first player an app meets: only what differs
            Case("nothing, the player's own settings", "all", false, App.Opening, false, () => { }, "", wide: "");
            Case("the player's own settings", "all", false, App.Opening, false, () =>
                SettingsService.Update(s => { s.PauseWhenCovered = "fullscreen"; s.AutoThrottleScenes = false; }), "", wide: "pause_when_covered=fullscreen scene_throttle=false");
            // a Play that is refused leaves the bar, and so the rotation that plays on, as they were
            foreach (var target in new[] { "all", "s2" })
                foreach (var app in Enum.GetValues<App>())
                    Case($"a refused Play on {target} × {app}", target, true, app, false, () =>
                    {
                        var bar = JsonSerializer.Serialize(PlaylistService.LoadState(target));
                        var why = Liascape.Web.AppOps.PlayPlaylist([b, c], new() { OverrideGlobalSettings = true, IntervalSeconds = 0, SwitchWhenVideoEnds = false, Order = PlaylistOrder.Shuffle }, target: target);
                        if (!why.Contains("interval greater than 0")) fails.Add($"saved in a restart: a refused Play on {target} × {app}: answered `{why}`, proved nothing");
                        var now = JsonSerializer.Serialize(PlaylistService.LoadState(target));
                        if (now != bar) fails.Add($"saved in a restart: a refused Play on {target} × {app}: the bar became {now}, want it as it was set: {bar}");
                    }, "");
            // no restart: the globals and the bar's own value saved before either reaches the player, the same in both
            foreach (var app in new[] { App.Here, App.Reopened })
                Case($"the same interval saved for all and as the playlist's own at once × {app}", "all", false, app, null, () =>
                {
                    var was = SettingsService.Load();
                    var now = SettingsService.Update(s => s.GlobalIntervalSeconds = 60);
                    Bar("all", p => { p.Settings.OverrideGlobalSettings = true; p.Settings.IntervalSeconds = 60; p.Settings.SwitchWhenVideoEnds = false;
                        p.Settings.TransitionEnabled = true; p.Settings.TransitionEffectIds = ["fade"]; p.Settings.TransitionDurationMs = 300; }); // as the globals
                    Liascape.Web.AppOps.ApplySettingsToRotations(was, now);
                }, "interval_ms=60000");
        }
        finally
        {
            LiascapePlayerClient.ResetShared();
            foreach (var target in new[] { "all", "s2" }) File.Delete(PlaylistService.StatePath(target));
            File.Delete(ScreensService.FilePath);
            if (settingsWere != null) File.WriteAllBytes(SettingsService.FilePath, settingsWere); else File.Delete(SettingsService.FilePath);
            try { Directory.Delete(tmp, true); } catch { }
        }
    }

    // ---- a rotation ended while no player runs: the next one brings it back from its snapshot and is told to end it before
    // anything else (PlayerProgram.End), or it would move on from the wallpaper the user picked. Not one played again since,
    // nor another screen's ----------------------------------------------------------------------------------------------
    private static void EndedWithoutPlayerAssertions(List<string> fails)
    {
        var tmp = Path.Combine("/tmp", $"lsp-ended-{Environment.ProcessId}");
        Directory.CreateDirectory(tmp);
        string a = Path.Combine(tmp, "a.mp4"), b = Path.Combine(tmp, "b.mp4"), c = Path.Combine(tmp, "c.mp4");
        foreach (var f in new[] { a, b, c }) File.WriteAllText(f, "");
        const string outputs = """[{"name":"VIRTUAL-1","group":"all","enabled":true},{"name":"VIRTUAL-2","group":"s2","enabled":true}]""";
        int n = 0;
        LiascapePlayerProgram.Spec Rotation(string target) =>
            LiascapePlayerProgram.BuildSpec([a, b], new AppSettings(), null, shuffle: false, intervalSeconds: 30, advance: false, key: "name:A", target: target);
        // `target`'s rotation plays, then the player goes (`crash`: its socket file stays); `reopened`: another backend saw it
        // play last. `then` acts, handed what brings the player back from its snapshot, on the queue. → the new player's log
        void Case(string what, string target, bool crash, bool reopened, Action<PlayerProgram, Action> then, Func<ProgramPlayer, List<string>, string?> wrong)
        {
            var prog = PlayerProgram.For(target);
            LiascapePlayerMedia.ForgetIntent(); LiascapePlayerMedia.ForgetScreenIntent(null);
            var sock = Path.Combine(tmp, $"{++n}.sock");
            using var player = new ProgramPlayer(sock, prog.Id) { Outputs = outputs };
            ProgramPlayer? next = null;
            what = $"ended without a player: {what} × {target} × {(crash ? "a crash" : "a clean exit")}{(reopened ? " × reopened" : "")}";
            void Settle() { for (int i = 0; i < 4; i++) if (!LiascapePlayerMedia.Drain().Wait(8000)) fails.Add($"{what}: the queue never drained"); }
            void NewApp()
            {
                LiascapePlayerClient.ResetShared();
                foreach (var p in PlayerProgram.Known) p.Forget();
                LiascapePlayerClient.Shared = new LiascapePlayerClient(sock) { AutoSpawn = false };
                LiascapePlayerMedia.Hook();
            }
            try
            {
                NewApp();
                LiascapePlayerScreens.Sync().Wait(8000);
                var load = prog.Load(Rotation(target), "start", 0, keepPause: true);
                if (!load.Wait(15_000) || load.Result != null) { fails.Add($"{what}: the rotation didn't load"); return; }
                Settle();
                player.Gone(crash);
                if (reopened) { NewApp(); LiascapePlayerProgram.Startup(); }
                then(prog, () => next = new ProgramPlayer(sock, prog.Id, player) { Outputs = outputs });
                Settle();
                for (int i = 0; i < 3 && LiascapePlayerClient.Shared.TryCall("hello", null, 2000) == null; i++) { }
                Settle();
                if (next == null) { fails.Add($"{what}: no new player, proved nothing"); return; }
                // what decides: the rotation ended, played or set, a wallpaper put on screen
                var log = next.Log().Where(x => x.Cmd is "destroy" or "create" or "transition" or "program.play"
                        || (x.Cmd == "set" && x.Path.StartsWith(prog.Id + ".", StringComparison.Ordinal)))
                    .Select(x => x.Cmd == "destroy" ? $"destroy {x.Value}" : x.Cmd == "set" ? $"set {x.Path}" : x.Cmd).ToList();
                if (wrong(next, log) is string why) fails.Add($"{what}: {why} (the new player was sent `{string.Join(", ", log)}`)");
            }
            finally
            {
                LiascapePlayerProgram.Serving = false;
                LiascapePlayerMedia.ForgetIntent(); LiascapePlayerMedia.ForgetScreenIntent(null); LiascapePlayerMedia.ForgetLayouts();
                LiascapePlayerClient.ResetShared();
                foreach (var p in PlayerProgram.Known) p.Forget();
                next?.Dispose();
            }
        }
        try
        {
            ScreensService.Update(f =>
            {
                f.NextId = 3;
                f.Screens = [new() { Id = "s1", Name = "Left", Connector = "VIRTUAL-1" }, new() { Id = "s2", Name = "Right", Connector = "VIRTUAL-2", Follow = false }];
            });
            foreach (var target in new[] { "all", "s2" })
                foreach (var crash in new[] { false, true })
                    foreach (var reopened in new[] { false, true })
                    {
                        // the queue of an Apply (PlayerHelper.Apply / ApplyOnScreen); its switch starts the player
                        Case("a wallpaper", target, crash, reopened, (prog, start) =>
                        {
                            prog.End();
                            LiascapePlayerMedia.QueueEssential(start);
                            LiascapePlayerMedia.QueueSwitch(b, new AppSettings(), null, target);
                        }, (_, log) => log.Distinct().SequenceEqual([$"destroy {PlayerProgram.For(target).Id}", "transition"]) && log.Count(x => x != "transition") == 1 ? PlayerProgram.For(target).Owns ? "the backend still counts the rotation" : null
                            : "want its destroy, then the switch, nothing else");
                        // the switch found no player either; one comes back by itself
                        Case("a wallpaper no player took", target, crash, reopened, (prog, start) =>
                        {
                            prog.End();
                            LiascapePlayerMedia.QueueSwitch(b, new AppSettings(), null, target);
                            LiascapePlayerMedia.QueueEssential(start);
                        }, (_, log) => log.FirstOrDefault() != $"destroy {PlayerProgram.For(target).Id}" || log.Count(x => x.StartsWith("destroy", StringComparison.Ordinal)) != 1 || log.Any(x => x.StartsWith("set", StringComparison.Ordinal))
                            ? "want one destroy, before anything else" : null);
                        foreach (var from in new[] { "start", "resume" })
                            Case($"a wallpaper, then a Play ({from})", target, crash, reopened, (prog, start) =>
                            {
                                prog.End();
                                LiascapePlayerMedia.QueueEssential(start);
                                _ = prog.Load(Rotation(target), from, 0, keepPause: true);
                            }, (_, log) => log.Any(x => x.StartsWith("destroy", StringComparison.Ordinal)) || !log.Contains("program.play") ? "want the rotation played, never ended" : null);
                    }
            // All's rotation ends beside a screen's own one, which plays on
            Case("a wallpaper on All", "s2", false, false, (_, start) =>
            {
                PlayerProgram.All.End();
                LiascapePlayerMedia.QueueEssential(start);
                LiascapePlayerMedia.QueueSwitch(c, new AppSettings(), null);
            }, (next, log) => log.Contains("destroy prog:s2") || next.Prop("key") != "\"name:A\"" || !PlayerProgram.For("s2").Owns ? "want s2's own rotation left alone" : null);
            // …and a stalled player whose rotation moved on before it could be told
            {
                var sock = Path.Combine(tmp, "stalled.sock");
                using var player = new ProgramPlayer(sock);
                LiascapePlayerClient.Shared = new LiascapePlayerClient(sock) { AutoSpawn = false };
                var load = LiascapePlayerProgram.Load(Rotation("all"), "start", 0, keepPause: true);
                if (!load.Wait(15_000) || load.Result != null) fails.Add("ended in a stall: the rotation didn't load");
                player.Clear();
                player.DelayMs["destroy"] = 1500;
                PlayerProgram.All.End();
                using (var e = JsonDocument.Parse($$"""{"id":"prog:main","path":{{JsonSerializer.Serialize(b)}},"index":1}""")) PlayerProgram.All.OnEvent("program.current", e.RootElement);
                LiascapePlayerMedia.Drain().Wait(5000);
                player.DelayMs.Clear();
                int Destroys() => player.Log().Count(x => x.Cmd == "destroy");
                // the probe finds it answering again (3 s after the lost request at the earliest), then the retry
                for (var sw = Stopwatch.StartNew(); Destroys() < 2 && sw.ElapsedMilliseconds < 8000; Thread.Sleep(50)) { }
                if (Destroys() != 2) fails.Add($"ended in a stall: the rotation moved on, then was sent {Destroys()} destroys, want the lost one and its retry");
            }
        }
        finally
        {
            LiascapePlayerClient.ResetShared();
            foreach (var p in PlayerProgram.Known) p.Forget();
            LiascapePlayerMedia.ForgetIntent();
            File.Delete(ScreensService.FilePath);
            try { Directory.Delete(tmp, true); } catch { }
        }
    }

    // ---- a wallpaper picked in place of a playlist while no player could be started, then the app closed: the next player
    // brings the playlist back from its snapshot, and who meets it (the app, `liascape restore`) knows the pick only from the
    // saved session. That one says the playlist ended, so it goes and the pick plays; any other session, or a pick that can't
    // play now, leaves the playlist alone (LiascapePlayerProgram.EndReplaced) --------------------------------------------
    private static void ReplacedRotationAssertions(List<string> fails)
    {
        var tmp = Path.Combine("/tmp", $"lsp-replaced-{Environment.ProcessId}");
        Directory.CreateDirectory(tmp);
        string a = Path.Combine(tmp, "a.mp4"), b = Path.Combine(tmp, "b.mp4"), pick = Path.Combine(tmp, "pick.mp4"), gone = Path.Combine(tmp, "gone.mp4");
        foreach (var f in new[] { a, b, pick }) File.WriteAllText(f, "");
        var binWas = Environment.GetEnvironmentVariable("LIASCAPE_PLAYER_BIN");
        int n = 0;
        LastSession One(string path) => new() { Paths = [path] };
        LastSession List() => new() { Paths = [a, b], Playlist = true };
        void Saved(LastSession? all, LastSession? own, bool follow)
        {
            SettingsService.Update(s => { s.LastSession = all; s.AutoMute = false; });
            ScreensService.Update(f =>
            {
                f.NextId = 3;
                f.Screens = [new() { Id = "s1", Name = "Left", Connector = "VIRTUAL-1" },
                    new() { Id = "s2", Name = "Right", Connector = "VIRTUAL-2", Follow = follow, Session = own }];
            });
        }
        void Settle(string what) { for (int i = 0; i < 4; i++) if (!LiascapePlayerMedia.Drain().Wait(8000)) fails.Add($"{what}: the queue never drained"); }
        void NewApp(string sock)
        {
            LiascapePlayerProgram.Serving = false;
            LiascapePlayerMedia.ForgetIntent(); LiascapePlayerMedia.ForgetScreenIntent(null);
            LiascapePlayerClient.ResetShared();
            foreach (var p in PlayerProgram.Known) p.Forget();
            LiascapePlayerClient.Shared = new LiascapePlayerClient(sock) { AutoSpawn = false };
            LiascapePlayerMedia.Hook();
        }
        // the programs ended, the switches and the plays, in the order the player was sent them
        List<string> Did(ProgramPlayer p) => p.Log().Where(x => x.Cmd is "destroy" or "create" or "transition" or "program.play").Select(x =>
        {
            if (x.Cmd == "destroy") return "end " + x.Value;
            if (x.Cmd != "transition") return x.Cmd;
            using var req = JsonDocument.Parse(x.Value);
            return $"{req.RootElement.GetProperty("outputs").GetString()} → {Path.GetFileName(req.RootElement.GetProperty("to").GetProperty("path").GetString())}";
        }).ToList();
        // a player back from its snapshot: `id` plays a and b (at b now), `also` run beside it
        ProgramPlayer Restored(string sock, string id, string[] also, bool own)
        {
            var player = new ProgramPlayer(sock, id)
            {
                Outputs = $$"""[{"name":"VIRTUAL-1","group":"all","enabled":true},{"name":"VIRTUAL-2","group":"{{(own ? "s2" : "all")}}","enabled":true}]""",
                Shows = new() { ["VIRTUAL-1"] = b, ["VIRTUAL-2"] = b },
            };
            player.Holds("name:A", a, b);
            foreach (var p in also) player.Also.Add(p);
            return player;
        }
        void Case(string what, string id, string[] also, LastSession? all, LastSession? own, bool follow, params string[] want)
        {
            foreach (var by in new[] { "the app", "a restore" })
            {
                var said = $"replaced × {what} × met by {by}";
                var sock = Path.Combine(tmp, $"{++n}.sock");
                Saved(all, own, follow);
                using var player = Restored(sock, id, also, own: also.Contains("prog:s2") || id == "prog:s2" || !follow);
                try
                {
                    NewApp(sock);
                    if (by == "the app") { LiascapePlayerProgram.Startup(); _ = LiascapePlayerScreens.Sync(); }
                    else
                        try { PlayerHelper.Restore(); }
                        catch (InvalidOperationException e) { fails.Add($"{said}: {e.Message}"); }
                    Settle(said);
                    var did = Did(player);
                    if (!did.SequenceEqual(want)) fails.Add($"{said}: the player was sent [{string.Join(", ", did)}], want [{string.Join(", ", want)}]");
                    foreach (var p in also.Append(id))
                        if (PlayerProgram.For(p == "prog:main" ? "all" : p[5..]).IsActive == want.Contains("end " + p)) fails.Add($"{said}: the backend counts {p} as {(want.Contains("end " + p) ? "playing" : "ended")}");
                }
                finally { NewApp(Path.Combine(tmp, "none.sock")); }
            }
        }
        try
        {
            Case("a wallpaper on All", "prog:main", [], One(pick), null, true, "end prog:main", "out:* → pick.mp4");
            Case("a wallpaper on a screen", "prog:s2", [], One(b), One(pick), false, "end prog:s2", "outs:s2 → pick.mp4");
            Case("a wallpaper on a screen, All's playlist beside it", "prog:s2", ["prog:main"], List(), One(pick), false, "end prog:s2", "outs:s2 → pick.mp4");
            Case("a wallpaper on All, a screen's playlist beside it", "prog:main", ["prog:s2"], One(pick), List(), false, "end prog:main", "outs:all → pick.mp4");
            Case("a wallpaper on All, a screen's playlist ended with it", "prog:main", ["prog:s2"], One(pick), null, true, "end prog:s2", "end prog:main", "out:* → pick.mp4");
            Case("the wallpaper the playlist is at", "prog:main", [], One(b), null, true, "end prog:main");
            // the playlist plays on: it is the saved session, at whatever item; nothing is saved; the pick is gone
            Case("the playlist played last", "prog:main", [], List(), null, true);
            Case("a playlist per screen", "prog:main", ["prog:s2"], List(), List(), false);
            Case("no saved session", "prog:main", ["prog:s2"], null, null, false);
            Case("a pick whose file is gone", "prog:main", [], One(gone), null, true);

            // an edit of its bar waits, and is pushed before the app has compared anything: it never reaches the playlist
            {
                const string said = "replaced × an edit pushed first";
                var sock = Path.Combine(tmp, "edit.sock");
                Saved(One(pick), null, true);
                PlaylistService.UpdateState("all", _ => new CustomPlaylist { VideoPaths = [b], Name = "A" });
                using var player = Restored(sock, "prog:main", [], own: false);
                NewApp(sock);
                MissedEdits.Keep("all", new(0, [new("name:A", MissedEdits.ListId([a, b]))]));
                if (MissedEdits.Of("all") == null) fails.Add($"{said}: no edit waited, proved nothing");
                PlayerProgram.All.PushItems();
                LiascapePlayerProgram.Startup();
                Settle(said);
                if (player.Sets("prog:main.items").Count > 0) fails.Add($"{said}: the playlist about to end was given it");
                if (!Did(player).SequenceEqual(["end prog:main", "out:* → pick.mp4"])) fails.Add($"{said}: the player was sent [{string.Join(", ", Did(player))}]");
                if (MissedEdits.Of("all") != null) fails.Add($"{said}: it still waits");
                File.Delete(PlaylistService.StatePath("all"));
                NewApp(Path.Combine(tmp, "none.sock"));
            }

            // the player refuses the pick's switch: `liascape restore` says so, never an exit 0 over the playlist's last frame
            {
                const string said = "replaced × the switch refused";
                var sock = Path.Combine(tmp, "refused.sock");
                Saved(One(pick), null, true);
                using var player = Restored(sock, "prog:main", [], own: false);
                player.Refuse.Add("transition");
                NewApp(sock);
                string? why = null;
                try { PlayerHelper.Restore(); } catch (InvalidOperationException e) { why = e.Message; }
                if (why?.Contains("pick.mp4") != true) fails.Add($"{said}: the restore said {why ?? "nothing"}");
                Settle(said);
                NewApp(Path.Combine(tmp, "none.sock"));
            }

            // the player ends the playlist and then stalls, at the unpause or a read before the switch: once it answers again the
            // pick goes on, playing, with nobody asking for anything (`twice`: it stalls once more while that is made up for)
            foreach (var (at, nth, twice) in new[] { ("set", 1, false), ("state", 1, false), ("state", 2, false), ("set", 1, true) })
            {
                string said = $"replaced × a stall after its end, at `{at}` {nth}{(twice ? ", twice" : "")}";
                var sock = Path.Combine(tmp, $"stall-{at}-{nth}-{twice}.sock");
                Saved(One(pick), null, true);
                using var answers = new ManualResetEventSlim();
                using var again = new ManualResetEventSlim(!twice);
                using var player = Restored(sock, "prog:main", [], own: false);
                bool ended = false, stalled = false, stalledAgain = false;
                int seen = 0;
                player.BeforeAnswer = cmd =>
                {
                    if (cmd == "destroy") { ended = true; return; }
                    if (answers.IsSet) { stalledAgain |= cmd == at; if (stalledAgain) again.Wait(20_000); return; }
                    if (ended && !stalled && cmd == at && Interlocked.Increment(ref seen) == nth) stalled = true;
                    if (stalled) answers.Wait(20_000);
                };
                NewApp(sock);
                LiascapePlayerProgram.Startup();
                Settle(said);
                if (!stalled || Did(player).Contains("out:* → pick.mp4")) fails.Add($"{said}: it never stalled before the switch, proved nothing");
                player.Clear();
                answers.Set();
                if (twice)
                {
                    for (var sw = Stopwatch.StartNew(); !stalledAgain && sw.ElapsedMilliseconds < 10_000; Thread.Sleep(50)) { }
                    Settle(said);
                    if (!stalledAgain || Did(player).Count > 0) fails.Add($"{said}: it never stalled again before the switch, proved nothing");
                    player.Clear();
                    again.Set();
                }
                for (var sw = Stopwatch.StartNew(); Did(player).Count == 0 && sw.ElapsedMilliseconds < 10_000; Thread.Sleep(50)) { }
                Settle(said);
                if (!Did(player).SequenceEqual(["out:* → pick.mp4"])) fails.Add($"{said}: answering again it was sent [{string.Join(", ", Did(player))}], want [out:* → pick.mp4]");
                if (at == "set" && !player.Sets("player.paused").SequenceEqual(["false"])) fails.Add($"{said}: answering again it was sent player.paused [{string.Join(", ", player.Sets("player.paused"))}], want [false]");
                NewApp(Path.Combine(tmp, "none.sock"));
            }

            // picked with the player up, which crashed before its snapshot had it: the same, in the app that picked it
            {
                const string said = "replaced × a snapshot from before the pick";
                var sock = Path.Combine(tmp, "behind.sock");
                Saved(List(), null, true);
                using var player = Restored(sock, "prog:main", [], own: false);
                NewApp(sock);
                LiascapePlayerProgram.Startup();
                Settle(said);
                using var snapshot = new ProgramPlayer(Path.Combine(tmp, "snapshot.sock"));
                snapshot.Holds("name:A", a, b);
                LiascapePlayerProgram.End();
                LiascapePlayerMedia.QueueSwitch(pick, SettingsService.Load(), null);
                SettingsService.Update(s => s.LastSession = One(pick));
                Settle(said);
                player.Gone(crash: true);
                using var next = new ProgramPlayer(sock, "prog:main", player, snapshot) { Outputs = player.Outputs, Shows = new() { ["VIRTUAL-1"] = b, ["VIRTUAL-2"] = b } };
                for (int i = 0; i < 3 && LiascapePlayerClient.Shared.TryCall("hello", null, 2000) == null; i++) { }
                Settle(said);
                if (!Did(next).SequenceEqual(["end prog:main", "out:* → pick.mp4"])) fails.Add($"{said}: the new player was sent [{string.Join(", ", Did(next))}]");
                NewApp(Path.Combine(tmp, "none.sock"));
            }

            // a Play in the new app, before the player is back: that playlist plays, whatever was saved before
            {
                const string said = "replaced × a Play since";
                var sock = Path.Combine(tmp, "play.sock");
                Saved(One(pick), null, true);
                NewApp(sock);
                LiascapePlayerProgram.Startup();
                ProgramPlayer? player = null;
                LiascapePlayerMedia.QueueEssential(() => player = Restored(sock, "prog:main", [], own: false));
                _ = LiascapePlayerProgram.Load(LiascapePlayerProgram.BuildSpec([a, b], new AppSettings(), null, false, 30, false, key: "name:A"), "start", 0, keepPause: true);
                Settle(said);
                if (!Did(player!).SequenceEqual(["program.play"])) fails.Add($"{said}: the player was sent [{string.Join(", ", Did(player!))}], want its play alone");
                player!.Dispose();
                NewApp(Path.Combine(tmp, "none.sock"));
            }

            // …and a Play is saved as the session before the player has its playlist: whoever meets that player in between (the
            // app starting while a keybind plays it) would take the wallpaper saved before for a pick made since
            {
                const string said = "replaced × a Play's session";
                var sock = Path.Combine(tmp, "order.sock");
                var bin = Path.Combine(tmp, "stub");
                File.WriteAllText(bin, "#!/bin/sh\nexit 1\n");
                File.SetUnixFileMode(bin, UnixFileMode.UserRead | UnixFileMode.UserWrite | UnixFileMode.UserExecute);
                Environment.SetEnvironmentVariable("LIASCAPE_PLAYER_BIN", bin);
                Saved(One(pick), null, true);
                bool? list = null;
                using var player = new ProgramPlayer(sock) { Shows = new() };
                player.BeforeAnswer = cmd => { if (cmd == "create") list ??= SettingsService.Load().LastSession?.Playlist; };
                NewApp(sock);
                // another process holds the settings for a moment, so the save can't win by luck
                using var held = new ManualResetEventSlim();
                var hold = Task.Run(() => { using var _ = new FileStream(SettingsService.FilePath + ".lock", FileMode.OpenOrCreate, FileAccess.ReadWrite, FileShare.None); held.Set(); Thread.Sleep(1500); });
                held.Wait(5000);
                var why = Liascape.Web.AppOps.PlayPlaylist([a, b], new PlaylistSettings { OverrideGlobalSettings = true, IntervalSeconds = 30 });
                hold.Wait(5000);
                Settle(said);
                if (why != "") fails.Add($"{said}: not played ({why})");
                else if (list != true) fails.Add($"{said}: the player was given the playlist while the saved session was {(list == null ? "unread (no `create`)" : "still the wallpaper")}");
                NewApp(Path.Combine(tmp, "none.sock"));
            }
        }
        finally
        {
            Environment.SetEnvironmentVariable("LIASCAPE_PLAYER_BIN", binWas);
            LiascapePlayerClient.ResetShared();
            LiascapePlayerMedia.ForgetIntent(); LiascapePlayerMedia.ForgetScreenIntent(null); LiascapePlayerMedia.ForgetLayouts();
            foreach (var p in PlayerProgram.Known) p.Forget();
            foreach (var file in new[] { ScreensService.FilePath, SettingsService.FilePath, PlaylistService.StatePath("all") }) File.Delete(file);
            try { Directory.Delete(tmp, true); } catch { }
        }
    }

    // ---- a renamed playlist's resume point: the log of moves and who is sent it (LiascapePlayerProgram.MovePoint) ---------
    // Each player process gets the whole log, oldest first, once and again after each rename; one that wasn't running when a
    // playlist was renamed gets it when it is met; an older player that refuses the verb is asked once and fails nothing. Every
    // rotation that plays the playlist has the new key at once (PlayerProgram.Rekeyed).
    private static void PlaylistMoveAssertions(List<string> fails)
    {
        string tmp = Path.Combine("/tmp", $"lsp-moves-{Environment.ProcessId}");
        string? was = Environment.GetEnvironmentVariable("XDG_DATA_HOME");
        Directory.CreateDirectory(tmp);
        try
        {
            Environment.SetEnvironmentVariable("XDG_DATA_HOME", tmp);
            if (!PlaylistMoves.FilePath.StartsWith(tmp, StringComparison.Ordinal))
            {
                fails.Add($"playlist moves: the log ({PlaylistMoves.FilePath}) is not under the private data dir: not run");
                return;
            }
            ScriptedPlayer Player(string name, int pid)
            {
                var p = new ScriptedPlayer(Path.Combine(tmp, name)) { Result = cmd => cmd switch
                {
                    "hello" => $"{{\"pid\":{pid},\"capabilities\":[]}}",
                    "program.rekey" => "{\"applied_seq\":1,\"applied\":1}",
                    _ => "{}",
                } };
                LiascapePlayerClient.Shared = new LiascapePlayerClient(p.Path) { AutoSpawn = false };
                return p;
            }
            // the `from>to` lists of the requests a player got, one string each
            string Got(ScriptedPlayer p) => string.Join(" | ", p.Asked.Where(a => a.Cmd == "program.rekey").Select(a =>
            {
                using var d = JsonDocument.Parse(a.Args);
                long seq = 0; bool rising = true;
                var moves = d.RootElement.GetProperty("moves").EnumerateArray().Select(m =>
                {
                    long s = m.GetProperty("seq").GetInt64(); rising &= s > seq; seq = s;
                    return $"{m.GetProperty("from").GetString()}>{m.GetProperty("to").GetString()}";
                }).ToList();
                return string.Join(" ", moves) + (rising ? "" : " (seq not rising)");
            }));
            void Check(string what, ScriptedPlayer p, string want)
            {
                if (!LiascapePlayerMedia.Drain().Wait(8000)) fails.Add($"playlist moves: {what}: the queue never drained");
                if (Got(p) is var got && got != want) fails.Add($"playlist moves: {what}: sent `{got}`, want `{want}`");
            }

            LiascapePlayerClient.Shared = new LiascapePlayerClient(Path.Combine(tmp, "none.sock")) { AutoSpawn = false };
            LiascapePlayerProgram.MovePoint("name:A", "name:B"); // no player runs
            LiascapePlayerProgram.MovePoint("name:B", "name:B"); // the same name: no move
            using (var first = Player("1.sock", Environment.ProcessId))
            {
                LiascapePlayerMedia.Hook();
                LiascapePlayerClient.Shared.Call("hello", null, 2000); // any request meets it
                Check("a player met after a rename", first, "name:A>name:B");
                LiascapePlayerProgram.MovePoint("name:B", "name:C");
                Check("renamed again while it runs", first, "name:A>name:B | name:A>name:B name:B>name:C");
            }
            using (var older = Player("2.sock", 1))
            {
                older.Refuses = cmd => cmd == "program.rekey" ? "no_such_verb" : null;
                LiascapePlayerProgram.MovePoint("name:C", "name:D");
                Check("an older player", older, "name:A>name:B name:B>name:C name:C>name:D");
                LiascapePlayerProgram.MovePoint("name:D", "name:E");
                Check("…asked once", older, "name:A>name:B name:B>name:C name:C>name:D");
            }
            using (var next = Player("3.sock", Environment.ProcessId))
            {
                LiascapePlayerProgram.MovePoint("name:E", "name:F");
                Check("the next player", next, "name:A>name:B name:B>name:C name:C>name:D name:D>name:E name:E>name:F");
            }
            // the rotations that play it, All's and a screen's own: their key is the new name for whatever is loaded into a player
            // that lost them, and a new playlist of the old name is still another playlist (its key is sent)
            foreach (var prog in new[] { PlayerProgram.All, PlayerProgram.For("s2") })
            {
                using var fake = new ProgramPlayer(Path.Combine(tmp, prog.Target + ".sock"), prog.Id);
                LiascapePlayerClient.Shared = new LiascapePlayerClient(fake.Path) { AutoSpawn = false };
                string clip = Path.Combine(tmp, "a.mp4");
                var spec = LiascapePlayerProgram.BuildSpec([clip], new AppSettings(), null, shuffle: false, intervalSeconds: 30, advance: false, key: "name:Old");
                var load = prog.Load(spec, "start", 0, keepPause: true);
                if (!load.Wait(15_000) || load.Result != null) { fails.Add($"playlist moves: {prog.Id} didn't load"); prog.Forget(); continue; }
                LiascapePlayerProgram.MovePoint("name:Old", "name:New");
                LiascapePlayerMedia.Drain().Wait(8000);
                fake.Lose(); fake.Clear();
                prog.Reapply();
                LiascapePlayerMedia.Drain().Wait(8000);
                var made = fake.Log().FirstOrDefault(x => x.Cmd == "create").Value ?? "";
                if (!made.Contains("name:New") || made.Contains("name:Old")) fails.Add($"playlist moves: {prog.Id} lost after a rename: made again with {made} (want name:New)");
                LiascapePlayerProgram.MovePoint("name:New", "trash:pl-1");
                prog.SetItems([clip], "name:New");
                LiascapePlayerMedia.Drain().Wait(8000);
                // (the same list: sent as a new name of what plays, PlayerProgram.SetKey)
                var named = fake.Log().Where(x => x.Cmd == "program.rekey" && x.Value.Contains("\"key\"")).Select(x => x.Value).ToList();
                if (named.Count != 1 || !named[0].Contains("\"name:New\"") || !named[0].Contains(prog.Id))
                    fails.Add($"playlist moves: {prog.Id}: a new playlist of the deleted one's name: key(s) sent `{string.Join(" ", named)}`, want name:New");
                prog.Forget();
                LiascapePlayerClient.Shared.StopEvents();
            }
            for (int i = 0; i < PlaylistMoves.Max + 5; i++) PlaylistMoves.Add($"k{i}", $"k{i + 1}");
            var log = PlaylistMoves.Read();
            if (log.Count != PlaylistMoves.Max || log[^1].To != $"k{PlaylistMoves.Max + 5}")
                fails.Add($"playlist moves: the log keeps {log.Count} up to {log.LastOrDefault()?.To}, want the newest {PlaylistMoves.Max}");
        }
        finally
        {
            LiascapePlayerClient.ResetShared();
            Environment.SetEnvironmentVariable("XDG_DATA_HOME", was);
            try { Directory.Delete(tmp, true); } catch { }
        }
    }

    private static void VramHelloRaceAssertions(List<string> fails)
    {
        var tmp = Path.Combine("/tmp", $"lsp-vramrace-{Environment.ProcessId}");
        Directory.CreateDirectory(tmp);
        try
        {
            using var fake = new ScriptedPlayer(Path.Combine(tmp, "p.sock"));
            var client = new LiascapePlayerClient(fake.Path) { AutoSpawn = false };
            int pid = Environment.ProcessId;
            const string Switched = """{"program":"prog:main","from":"/nowhere/workshop/123/","to":"/nowhere/a.png","reason":"low_vram"}""";
            const string Held = """{"free_mib":300,"needed_mib":4368,"sources":["src1"]}""";
            string Hello(string? vram) => $"{{\"pid\":{pid},\"capabilities\":[]{vram}}}";
            void Live(string kind, string fields)
            {
                using var d = JsonDocument.Parse(fields);
                client.ApplyVramEvent(kind, d.RootElement);
            }
            string Now() => client.VramHold is { } h ? $"{h.StandIn ?? "held"} {h.FreeMib}/{h.NeededMib}" : "null";
            // `before`: the raced hello's (older) answer; `after`: the player's state once the event happened, what any
            // later hello answers. The snapshot turned down differs from what the events left, so the client asks once
            // more (a missed event can leave the line wrong: an event that changes nothing still turns a hello down).
            void HelloRacing(string? before, string? after, string kind, string fields, Func<bool> settled)
            {
                int served = 0;
                fake.Result = cmd => cmd != "hello" ? "{}" : Hello(Interlocked.Increment(ref served) == 1 ? before : after);
                // the event lands once, after this hello was asked and before its (older) answer
                int once = 0;
                fake.BeforeAnswer = cmd => { if (cmd == "hello" && Interlocked.Exchange(ref once, 1) == 0) Live(kind, fields); };
                client.Call("hello", null, 2000);
                fake.BeforeAnswer = null;
                var sw = Stopwatch.StartNew();
                while ((Volatile.Read(ref served) < 2 || !settled()) && sw.ElapsedMilliseconds < 2000) Thread.Sleep(10);
                if (Volatile.Read(ref served) < 2) fails.Add($"vram race ({kind}): no fresh hello after the turned-down snapshot ({Now()})");
            }

            // a hello with nothing racing it: its snapshot is the notice (a backend that connects mid-switch learns it)
            fake.Result = cmd => cmd == "hello" ? Hello($",\"vram_switch\":{Switched}") : "{}";
            client.Call("hello", null, 2000);
            if (client.VramHold?.StandIn != "switched") { fails.Add($"vram race: a hello's vram_switch alone → {Now()}, want the lighter item's notice"); return; }
            // `vram.switch_ended` after the hello was asked, its answer still naming the lighter item
            HelloRacing($",\"vram_switch\":{Switched}", null, "vram.switch_ended", """{"reason":"moved_on","program":"prog:main"}""", () => client.VramHold == null);
            if (client.VramHold != null) fails.Add($"vram race: a hello answered just before vram.switch_ended put the notice back ({Now()}), want null");
            // the hold: `vram.released` after the hello was asked, its answer still holding
            fake.Result = cmd => cmd == "hello" ? Hello($",\"vram_hold\":{Held}") : "{}";
            client.Call("hello", null, 2000);
            if (client.VramHold?.NeededMib != 4368) { fails.Add($"vram race: a hello's vram_hold alone → {Now()}, want the hold"); return; }
            HelloRacing($",\"vram_hold\":{Held}", null, "vram.released", """{"reason":"free"}""", () => client.VramHold == null);
            if (client.VramHold != null) fails.Add($"vram race: a hello answered just before vram.released put the hold back ({Now()}), want null");
            // …and the other way: a hello answered just before `vram.held` never clears the hold that event set
            HelloRacing(null, $",\"vram_hold\":{Held}", "vram.held", Held, () => client.VramHold?.NeededMib == 4368);
            if (client.VramHold?.NeededMib != 4368) fails.Add($"vram race: a hello answered just before vram.held cleared the hold ({Now()}), want it held");
            // a hold left over from a reconnect gap (its `vram.released` missed), then a `vram.switch_ended` that changes
            // nothing lands while the reconnect's hello is asked: that hello is turned down, the fresh one clears the line
            HelloRacing(null, null, "vram.switch_ended", """{"reason":"moved_on","program":"prog:main"}""", () => client.VramHold == null);
            if (client.VramHold != null) fails.Add($"vram race: a stale hold outlived a turned-down hello ({Now()}), want null");
            Live("vram.held", Held);
            // a later hello with nothing racing it is applied again (its snapshot is the truth from then on)
            fake.Result = cmd => cmd == "hello" ? Hello(null) : "{}";
            client.Call("hello", null, 2000);
            if (client.VramHold != null) fails.Add($"vram race: a quiet hello after a raced one → {Now()}, want null (applied)");

            // a player restart while the lighter item's notice shows: the new player's hello names none → the line drops it
            Live("vram.switched", Switched);
            if (client.VramHold?.StandIn != "switched") { fails.Add($"vram restart: vram.switched → {Now()}, want the notice"); return; }
            pid = 0x3FFFFFF0; // a new compositor pid
            client.Call("hello", null, 2000);
            if (client.PlayerPid != pid) fails.Add($"vram restart: the restarted player's hello left PlayerPid {client.PlayerPid}");
            if (client.VramHold != null) fails.Add($"vram restart: the notice outlived a player restart ({Now()}), want null");
        }
        catch (Exception e) { fails.Add($"vram race: {e.GetType().Name}: {e.Message}"); }
        finally { try { Directory.Delete(tmp, true); } catch { } }
    }

    // Is `pid` (still) a liascape-player process — the plain binary or a Nix `.liascape-player-wrapped`? By
    // `/proc/<pid>/exe`'s link target, never a cmdline substring: the client's own check.
    private static bool StillRunning(int pid) => LiascapePlayerClient.IsPlayerProcess(pid);

    // ---- binary resolution: a binary removed since it was found is looked for again ----------------------------------
    // A cached path whose file is gone let MissingReason pass and a switch queue a start that couldn't happen.
    private static void BinaryResolutionAssertions(List<string> fails)
    {
        var env = Environment.GetEnvironmentVariable("LIASCAPE_PLAYER_BIN");
        var tmp = Path.Combine(Path.GetTempPath(), $"lsp-bin-{Environment.ProcessId}");
        try
        {
            Directory.CreateDirectory(tmp);
            var bin = Path.Combine(tmp, "liascape-player");
            File.WriteAllText(bin, "#!/bin/sh\nexit 1\n");
            Environment.SetEnvironmentVariable("LIASCAPE_PLAYER_BIN", bin);
            if (PlayerStatus.ResolveBinary(fresh: true) != bin) fails.Add($"binary resolution: LIASCAPE_PLAYER_BIN={bin} not found ({PlayerStatus.ResolveBinary()})");
            else if (PlayerStatus.ResolveBinary() != bin) fails.Add("binary resolution: the binary found isn't kept while it's there");
            File.Delete(bin);
            if (PlayerStatus.ResolveBinary() == bin) fails.Add("binary resolution: a binary removed since it was found still resolves (the cached path)");
        }
        catch (Exception e) { fails.Add($"binary resolution: {e.GetType().Name}: {e.Message}"); }
        finally
        {
            Environment.SetEnvironmentVariable("LIASCAPE_PLAYER_BIN", env);
            PlayerStatus.ResolveBinary(fresh: true);
            try { Directory.Delete(tmp, true); } catch { }
        }
    }

    // A synthetic scene item folder (what liascape-player's tests/common::synthetic_scene writes): plays the
    // worker's synthetic renderer only when the player runs with LIASCAPE_PLAYER_ALLOW_SYNTHETIC_SCENES=1.
    internal static void SyntheticScene(string dir, string spec = "{\"pattern\":\"solid\",\"rgb\":[0,128,255],\"native\":[640,360]}")
    {
        Directory.CreateDirectory(dir);
        File.WriteAllText(Path.Combine(dir, "project.json"), "{\"type\":\"scene\",\"title\":\"synthetic\",\"file\":\"scene.json\",\"preview\":\"preview.png\"}");
        File.WriteAllBytes(Path.Combine(dir, "scene.pkg"), new byte[16]);
        File.WriteAllText(Path.Combine(dir, "liascape-synthetic.json"), spec);
        File.WriteAllBytes(Path.Combine(dir, "preview.png"), Convert.FromBase64String(
            "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAIAAACQd1PeAAAADElEQVR4nGNgaGgAAAMEAYFL09IQAAAAAElFTkSuQmCC"));
    }

    private static bool Clip(string path, string pattern)
    {
        try
        {
            var psi = new ProcessStartInfo("ffmpeg") { UseShellExecute = false, RedirectStandardError = true, RedirectStandardOutput = true };
            foreach (var x in new[] { "-nostdin", "-loglevel", "error", "-y", "-f", "lavfi", "-i", $"{pattern}=size=320x180:rate=30",
                         "-f", "lavfi", "-i", "sine=frequency=440:sample_rate=48000", "-t", "2", "-c:v", "libx264",
                         "-pix_fmt", "yuv420p", "-c:a", "aac", "-shortest", path })
                psi.ArgumentList.Add(x);
            using var p = Process.Start(psi)!;
            p.StandardOutput.ReadToEnd(); p.StandardError.ReadToEnd();
            p.WaitForExit(20000);
            return p.ExitCode == 0 && File.Exists(path);
        }
        catch { return false; }
    }
}
