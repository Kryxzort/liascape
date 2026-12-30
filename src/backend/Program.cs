using System;
using System.Collections.Generic;
using System.Linq;
using Liascape.Helpers;

namespace Liascape;

sealed class Program
{
    // The command line of `liascape-backend` — what the `liascape` launcher (scripts/liascape) hands every
    // subcommand but two: bare `liascape` opens the app, `liascape ctl …` goes to the player. No arguments
    // = `serve` (dev: `dotnet run --project src/backend`).
    public const string Usage = """
        usage: liascape [<command>]

          (no command)              open the app
          restore                   re-apply the last session (for autostart)
          next | previous           the next / previous wallpaper
          random                    a random library wallpaper
          play | stop | toggle-play
          toggle-pause | toggle-mute
          volume up | volume down   ±5 (the global volume or the playing wallpaper's — Settings)
          toggle-loop-current       keep playing the current wallpaper (no rotation, it loops) — again: rotate on
          apply <path>              play one wallpaper of the library
          switcher                  the quick switcher: pick a wallpaper on screen (bind it to a key)
          play-playlist [<name>]    play the playlist bar, or a saved playlist (into the bar)
          stop-playlist             end the rotation, keeping what plays
          kill                      stop the wallpaper without asking a running app
          ctl <verb> ['<json>']     the running player's control socket (state, logs, probe, …)
          serve                     the app's backend (the app starts it itself)

          --screen <name|connector|focused|all>   next / previous / random / toggle-loop-current on one screen (default: Settings → the All popover's "Keybinds act on"; focused: on Hyprland and Sway)

        The keybind commands go to the running app when one is open, else they run here.
        """;

    public static void Main(string[] args)
    {
        var tMain = DateTime.Now;
        // `--screen <name|connector|focused|all>`: a playback command on one screen; taken out (and checked) before any command runs —
        // `kill --screen DP-1` must refuse, never stop every screen
        string? screen = null;
        if (Array.IndexOf(args, "--screen") is var si && si >= 0)
        {
            if (si + 1 >= args.Length) { Console.Error.WriteLine("liascape: --screen needs a screen's name, its connector, focused or all"); Environment.ExitCode = 2; return; }
            screen = args[si + 1];
            args = args.Where((_, i) => i != si && i != si + 1).ToArray();
            var command = string.Join("-", args);
            if (!Liascape.Web.ScreenTarget.Commands.Contains(command))
            {
                Console.Error.WriteLine($"liascape: {Liascape.Web.ScreenTarget.OnlyThese(string.Join(" ", args))}");
                Environment.ExitCode = 2;
                return;
            }
        }
        var cmd = args.Length == 0 ? "serve" : args[0];

        switch (cmd)
        {
            case "help" or "--help" or "-h":
                Console.WriteLine(Usage);
                return;
            case "serve":
                // the user's mute outlives the app: without it every wallpaper played from here on would sound again
                // Guard: scripts/test-tray.sh § mute
                PlayerHelper.LoadUserMuteState();
                // Headless web backend for the Electron/React UI. Blocks. The Electron shell spawns this and
                // reads the chosen port from ~/.config/liascape/serve.port.
                Liascape.Web.ServerHost.Run(args.Skip(1).ToArray());
                return;
            // hidden: the previews still to make after the app quit, at idle priority (Web/PreviewWorker.cs: serve's stop starts it)
            case "previews-worker":
                Environment.Exit(Liascape.Web.PreviewWorker.Run(args.Skip(1).ToArray()));
                return;
            // hidden: MpvPropertyMap + protocol round-trip against a private headless liascape-player (PASS/FAIL)
            case "player-selftest":
                Environment.Exit(Liascape.Player.LiascapePlayerSelfTest.Run(args.ElementAtOrDefault(1)));
                return;
            // hidden: the Steam password sign-in's plumbing (scripted sign-in, no real account) + unsubscribes and the sign-in
            // (a stub xdg-open records any page); needs a private HOME and XDG folders under /tmp or /dev/shm
            case "steam-selftest":
                Environment.Exit(Liascape.Web.SteamSelfTest.Run());
                return;
            // hidden: Browse's sources against saved pages and a fake Wallpaper Engine folder (scripts/test-fixtures/scrapers/)
            case "scraper-selftest":
                Environment.Exit(Liascape.Scrapers.ScraperSelfTest.Run(args.Skip(1).ToArray()));
                return;
            // hidden: the web API's JSON shapes as TypeScript (Web/ApiShapes.cs), for app/ui/src/api/backend.gen.ts
            case "api-shapes":
                Console.Write(Liascape.Web.ApiShapes.Generate());
                return;
            // hidden: what "Start with your desktop" sees here (Helpers/Autostart.cs Check, read-only), as JSON: the
            // detection cases of scripts/test-autostart.sh
            case "autostart-check":
                Console.WriteLine(System.Text.Json.JsonSerializer.Serialize(Autostart.Check(SettingsService.Load())));
                return;
            // hidden: the Workshop through the running Steam client as Wallpaper Engine (Helpers/SteamClientUgc.cs) — the
            // backend's child (`session`: JSON commands on stdin, JSON lines on stdout; `probe`); never run by hand
            case "steam-ugc":
                Environment.Exit(Liascape.Helpers.SteamClientUgc.RunChild(args.Skip(1).ToArray()));
                return;
            // hidden: `hidden-edit <library|browse> <hide|unhide> <key>…` — the hidden cards' file written from another process
            // than the backend (Helpers/HiddenItems.cs Change), for scripts/test-hidden.sh's cross-process writes
            case "hidden-edit" when args.Length >= 4 && HiddenItems.ValidScope(args[1]) && args[2] is "hide" or "unhide":
            {
                var keys = args.Skip(3).ToList();
                var hide = args[2] == "hide"
                    ? keys.ToDictionary(k => k, k => new HiddenItems.Entry { Title = k, HiddenAt = DateTime.UtcNow })
                    : new Dictionary<string, HiddenItems.Entry>();
                HiddenItems.Change(args[1], hide, args[2] == "unhide" ? keys : []);
                return;
            }
            // hidden: `hidden-start-over` — a damaged file set aside from another process (HiddenItems.StartOver), for the same test
            case "hidden-start-over":
                HiddenItems.StartOver(out _);
                return;
        }

        PlayerHelper.LoadUserMuteState();

        switch (cmd)
        {
            case "kill":
                PlayerHelper.Stop();
                // an older build's wallpaper still on screen goes too (no `serve` or `restore` may have run since the upgrade)
                // Guard: scripts/test-player-binary.sh § kill
                LegacyTakeover.StopWallpapers();
                DrainLiascapePlayerBeforeExit();
                return;
            case "restore":
                RunHeadlessAutoSync();
                try { PlayerHelper.Restore(); }
                catch (InvalidOperationException e)
                {
                    Console.Error.WriteLine($"liascape restore: {e.Message}");
                    Environment.ExitCode = 1;
                }
                DrainLiascapePlayerBeforeExit();
                return;
            // GET /tray's answer, read from the player itself: the tray's menu while no backend runs (src/tray/)
            case "tray-state":
                Console.WriteLine(System.Text.Json.JsonSerializer.Serialize(Liascape.Web.AppOps.TrayState()));
                return;
            // hidden: what the quick switcher lists (Web/SwitcherOps.cs), read here at every open, the app open or closed;
            // [--opened-on <json>] the screen it opened on, `-`: named on stdin once the switcher knows it
            case "switcher-list":
                Console.WriteLine(System.Text.Json.JsonSerializer.Serialize(Liascape.Web.SwitcherOps.List(() =>
                        args is not [_, "--opened-on", var on] ? null
                        : on == "-" ? Liascape.Web.SwitcherOps.OpenedOn.FromStdin() : Liascape.Web.SwitcherOps.OpenedOn.Parse(on)),
                    new System.Text.Json.JsonSerializerOptions(System.Text.Json.JsonSerializerDefaults.Web)));
                return;
            // hidden: a first frame for a quick switcher grid card (its `frameOf`), [<width>] px wide at most (the Library's
            // card width when none), made off the switcher's loop by its stills workers
            case "switcher-still" when args.Length is 2 or 3:
                if (Liascape.Web.SwitcherOps.Still(args[1], args.Length == 3 && int.TryParse(args[2], out var sw) ? sw : 0) is { } jpg) Console.WriteLine(jpg);
                else { Console.Error.WriteLine($"liascape switcher-still: no frame of {System.IO.Path.GetFileName(args[1])}"); Environment.ExitCode = 1; }
                return;
        }

        // A command with one argument (the tray's Recent and Playlists while no backend runs, the quick switcher's Enter,
        // which may name the saved playlist it was picked in as a second, and with `--opened-on <json>` the screen the
        // switcher opened on): handed to a running backend's route like an action, run here only when none answers
        Liascape.Web.SwitcherOps.OpenedOn? openedOn = null;
        if (args is ["switcher-pick", _, .., "--opened-on", var opened])
        {
            openedOn = Liascape.Web.SwitcherOps.OpenedOn.Parse(opened);
            args = args[..^2];
        }
        if (args is ["apply" or "play-playlist" or "switcher-pick", _] or ["switcher-pick", _, _])
        {
            var arg = args[1];
            string? inPlaylist = args.Length > 2 ? args[2] : null;
            var (route, body, run) = args[0] switch
            {
                "apply" => ("/apply", (object)new { path = arg }, (Func<string, string?>)Liascape.Web.AppOps.ApplyOne),
                "switcher-pick" => ("/switcher/pick", new { path = arg, playlist = inPlaylist, openedOn },
                    p => Liascape.Web.SwitcherOps.Pick(p, inPlaylist, openedOn)),
                _ => ("/playlist/play-named", new { name = arg }, n => Liascape.Web.AppOps.PlayNamedPlaylist(n)),
            };
            if (args[0] != "play-playlist" && !arg.StartsWith('/')) { Console.Error.WriteLine($"liascape {args[0]}: give the wallpaper's absolute path"); Environment.ExitCode = 2; return; }
            if (Liascape.Web.ActionForward.TryPost(route, body, args[0], out var fwdCode, out var fwdSaid))
            {
                if (fwdCode != 0 && fwdSaid != null) Console.Error.WriteLine($"liascape {args[0]}: {fwdSaid}");
                Environment.ExitCode = fwdCode;
                return;
            }
            // no backend: the screens are asked for first, as for the actions below (their scenes rule, their own rotations' end)
            Liascape.Player.LiascapePlayerScreens.EnsureSeen();
            if (run(arg) is string why)
            {
                Console.Error.WriteLine($"liascape {args[0]}: {why}");
                Environment.ExitCode = 1;
            }
            DrainLiascapePlayerBeforeExit();
            return;
        }

        // A keybind action: its words joined by `-` (`liascape volume up` = `liascape volume-up`).
        var action = string.Join("-", args);
        if (!Liascape.Web.AppOps.Actions.Contains(action))
        {
            Console.Error.WriteLine($"liascape: unknown command '{string.Join(" ", args)}'\n\n{Usage}");
            Environment.ExitCode = 2;
            return;
        }
        var name = string.Join(" ", args);
        // A running app backend owns the session: hand the action to it, so it acts on its own state
        // (history, timer, mute) and the UI hears about the switch. Run here only when none answers.
        var tFwd = DateTime.Now;
        if (Liascape.Web.ActionForward.TryForward(action, screen, out var code, out var message))
        {
            var start = System.Diagnostics.Process.GetCurrentProcess().StartTime;
            if ((DateTime.Now - start).TotalMilliseconds > 1500) // a keybind should feel instant
                Console.Error.WriteLine($"liascape {name}: slow — runtime start {(tMain - start).TotalMilliseconds:F0} ms, init {(tFwd - tMain).TotalMilliseconds:F0} ms, forward {(DateTime.Now - tFwd).TotalMilliseconds:F0} ms");
            if (message != null) (code == 0 ? Console.Out : Console.Error).WriteLine($"liascape {name}: {message}");
            Environment.ExitCode = code;
            return;
        }
        // no backend: this process knows neither the screens nor their programs until it asks the player, and the volume keys
        // would put the global over a screen's own and miss its playlist's next item. Guard: adapter IT § "screens: what
        // plays across replugs, restarts and screens out of use" (volume-up)
        Liascape.Player.LiascapePlayerScreens.EnsureSeen();
        if (Liascape.Web.AppOps.RunAction(action, screen, null, out var said) is string err)
        {
            Console.Error.WriteLine($"liascape {name}: {err}");
            Environment.ExitCode = 1;
        }
        else if (said != null) Console.WriteLine($"liascape {name}: {said}");
        DrainLiascapePlayerBeforeExit();
    }

    // liascape-player mutations are queued (fire-and-forget off the caller's thread — see
    // LiascapePlayerMedia.Queue / .claude/rules/backend/player-adapter.md § Threading) so the long-lived `serve`
    // backend's _lock never waits on the player. A one-shot CLI invocation (`kill`, a keybind action,
    // `restore`) has no such lifetime: if the process exits right after enqueueing a switch/set, the
    // queued work may never actually run (the whole CLR goes with it) — the exact gap this closes,
    // found by the on-machine acceptance round (`volume up` silently not reaching a live
    // liascape-player wallpaper). Bounded and a no-op when nothing was queued.
    internal static void DrainLiascapePlayerBeforeExit()
    {
        try
        {
            Liascape.Player.LiascapePlayerMedia.Drain().Wait(3000);
            Liascape.Player.LiascapePlayerMedia.WaitLayout(3000);
            Liascape.Player.LiascapePlayerMedia.Drain().Wait(3000);
        }
        catch { }
    }

    // Runs WE auto-import + playlist auto-add on `restore` and `serve` startup, so the library
    // stays populated.
    internal static void RunHeadlessAutoSync()
    {
        try
        {
            var settings = SettingsService.Load();
            // independent of auto-import too: the links into a Steam library that moved
            LibraryService.FollowMovedLinks(settings.WorkshopFolder);
            if (!settings.AutoAddWeWallpapersToLibrary) return;
            var newPaths = LibraryService.SyncWallpaperEngine(
                settings.WorkshopFolder, settings.AllowScenes, settings.CopyFilesInsteadOfSymlinking);
            AddToPlaylist(newPaths, live: false);
        }
        catch { }
    }

    // "Add new wallpapers to the playlist" (AutoAddLibraryToPlaylist): items new to the library join the playlist bar and a
    // playlist session's LastSession. `live`: saved through AppOps (a running rotation takes them at once) and every open page
    // re-reads the bar (a watched folder's or a folder import's items, mid-session).
    internal static void AddToPlaylist(System.Collections.Generic.List<string> newPaths, bool live)
    {
        var settings = SettingsService.Load();
        if (newPaths.Count == 0 || !settings.AutoAddLibraryToPlaylist) return;
        Liascape.Models.CustomPlaylist Added(Liascape.Models.CustomPlaylist? was)
        {
            var state = was ?? new Liascape.Models.CustomPlaylist();
            // a list of its own: the one before is what a running rotation's change is told from
            var paths = new System.Collections.Generic.List<string>(state.VideoPaths);
            var existing = new System.Collections.Generic.HashSet<string>(paths);
            foreach (var p in newPaths)
                if (existing.Add(p)) paths.Add(p);
            return new Liascape.Models.CustomPlaylist { VideoPaths = paths, Settings = state.Settings, Name = state.Name };
        }
        try
        {
            if (live)
            {
                Liascape.Web.AppOps.EditPlaylistState("all", Added);
                Liascape.Web.EventBus.Broadcast("playlist-changed", new Liascape.Web.Events.PlaylistChanged(null));
            }
            else PlaylistService.UpdateState("all", Added);
        }
        catch (DamagedFile.KeptException e) { Console.Error.WriteLine($"playlist: the new wallpapers aren't on it: {e.Message}"); } // they are in the library all the same

        if (settings.LastSession is { Playlist: true })
            SettingsService.Update(s =>
            {
                if (s.LastSession is not { Playlist: true } session) return; // a wallpaper picked meanwhile
                var had = new System.Collections.Generic.HashSet<string>(session.Paths);
                session.Paths = [.. session.Paths, .. newPaths.Where(had.Add)];
            });
    }
}
