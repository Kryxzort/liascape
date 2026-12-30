using System;
using System.Collections.Generic;
using System.IO;
using System.Linq;
using System.Text.Json;
using Liascape.Helpers;
using Liascape.Models;
using Liascape.Player;

namespace Liascape.Web;

// The quick switcher (`liascape switcher`, src/player/src/bin/liascape-switcher/): what it lists and what Enter does. The
// switcher runs `liascape-backend switcher-list` at every open, the app open or closed: everything here comes from the
// state files and the player, never from a running backend's memory, so both answer alike.
// Guard: scripts/test-switcher.sh § list, § pick
public static class SwitcherOps
{
    // `Card`: the grid card's picture, a JPEG or PNG (`WithCard`); `FrameOf`: the file whose first frame `switcher-still` makes for it (without a card a GIF, a WebP or a video; with
    // one the item's video, for a card the still is too small for), `Frame` that frame when the cache already has it.
    public sealed record Preview(string? Clip, string? Anim, string? Still, string? Card = null, string? FrameOf = null,
        string? Frame = null);
    public sealed record Item(string Path, string Title, bool Scene, string? WorkshopId, Preview Preview);

    // What the list shows (docs/decisions.md § "Open the quick switcher as its own small layer-shell client"):
    //   - the playlist bar holds items: them in the rotation's own play order (the player's, sequential or shuffled): what
    //     played to the left of what plays, the latest nearest, and what the coming nexts play to the right, in the order
    //     they play it (`upcoming`, to the cycle's end); with no rotation running, the bar's order (sequential) or the
    //     ones played lately to the left and the rest in the bar's order (shuffled);
    //   - else the library: the ones played lately to the left of what plays, the latest nearest, the rest by newest added
    //     to the right. What plays is in it even when it is hidden in the Library, or not in it.
    // `start` is what plays: the switcher opens on it. `items` is the whole library besides, by recent (typing searches
    // its first `library`), the list's indexes into it, then any playlist item the library doesn't list.
    // The bar, the rotation and what plays are those Enter goes on with (ScreenTarget.ForEnter, then ShownBy): the screen's
    // own, or All's. `openedOn` names the screen the switcher opened on; it may wait for it, so it is asked only when the
    // answer decides, and last: the library is read meanwhile.
    // Guard: scripts/test-switcher.sh § list ("…what the nexts play, in order"), § "list: the screen Enter acts on"
    public static object List(Func<OpenedOn?>? openedOn = null)
    {
        var s = SettingsService.Load();
        // null: hidden.json can't be read. The library is then left out of the list and the search, and `hiddenUnread` has the
        // switcher say so, never the hidden cards listed as if nothing were hidden; the playlists list as ever.
        // Guard: scripts/test-switcher.sh § "list: an unreadable list of hidden wallpapers"
        Dictionary<string, HiddenItems.Entry>? hidden = null;
        try { hidden = HiddenItems.Saved().Library; }
        catch (Exception e) { Console.Error.WriteLine($"switcher-list: {HiddenItems.FilePath} unreadable ({e.Message}): the library isn't listed"); }
        var lib = LibraryService.LoadAll()
            .Where(i => !string.IsNullOrEmpty(i.VideoPath) && Playable(i.VideoPath, i.IsScene, s))
            .GroupBy(i => i.VideoPath).Select(g => g.First())
            .ToList();
        var byPath = lib.ToDictionary(i => i.VideoPath);
        var widest = ClipStore.WidestFiles();

        var screens = ScreensService.Load();
        // with every screen following All it is All's list wherever it opened
        var opened = screens.Keybinds == "focused" && screens.Screens.Any(x => x.Use && !x.Follow) ? openedOn?.Invoke()?.Seen() : null;
        // One read of the player for the whole list: what plays and the rotation's order come from the same snapshot, so a
        // step between two reads can't mark another item playing than the one the list opens on. The program's own path
        // is what its order is about; with no rotation, the shown one. Guard: scripts/test-switcher.sh § list "a rotation that steps"
        var player = PlayerState.Read();
        AfterPlayerRead();
        // no player to say which screens are connected (Enter starts one): every one it knows
        var connected = player.Connected(screens) ?? screens.Screens.ToDictionary(x => x.Id, x => x.Connector);
        var shows = ScreenTarget.ShownBy(ScreenTarget.ForEnter(opened, screens, connected.Keys), screens);
        var po = player.Order(shows);
        var on = screens.Screens.Where(x => shows == "all" ? x.Follow : x.Id == shows)
            .Select(x => connected.GetValueOrDefault(x.Id)).OfType<string>().ToList();
        // no screen follows All: what any of them shows
        var cur = po?.Path ?? player.Shown(on.Count > 0 ? on : null);
        var recent = RecentWallpapers.Load();
        // what plays now heads "recent" even when no backend noted it (the player's own rotation with the app closed)
        if (cur != null) { recent.Remove(cur); recent.Insert(0, cur); }
        var rank = new Dictionary<string, int>();
        for (int i = 0; i < recent.Count; i++) rank.TryAdd(recent[i], i);

        // the library by recent: the search's corpus and the list without a playlist (hidden cards stay out of both, as the
        // Library hides them, but for the one that plays: the list opens on it)
        var shown = lib.Where(i => hidden != null && !hidden.ContainsKey(i.VideoPath))
            .OrderBy(i => rank.TryGetValue(i.VideoPath, out var r) ? r : int.MaxValue)
            .ThenByDescending(i => i.AddedAt)
            .ThenBy(i => i.Title, StringComparer.OrdinalIgnoreCase)
            .ToList();

        var items = shown.Select(i => ItemOf(i, widest)).ToList();
        var index = new Dictionary<string, int>();
        for (int i = 0; i < items.Count; i++) index[items[i].Path] = i;
        int IndexOf(string path)
        {
            if (index.TryGetValue(path, out var i)) return i;
            // a listed item the search doesn't find (hidden in the Library, or outside it)
            var item = byPath.TryGetValue(path, out var li) ? ItemOf(li, widest) : ItemOf(path, widest);
            items.Add(item);
            return index[path] = items.Count - 1;
        }

        var bar = PlaylistService.LoadState(shows);
        var barPaths = (bar?.VideoPaths ?? []).Where(p => !string.IsNullOrEmpty(p) && Playable(p, PlayerHelper.IsScenePath(p), s))
            .Distinct().ToList();
        string mode;
        List<string> order;
        int start = 0;
        if (barPaths.Count > 0)
        {
            mode = bar!.Settings.Order == PlaylistOrder.Shuffle ? "shuffle" : "sequential";
            var inBar = barPaths.ToHashSet();
            if (po != null && inBar.Contains(po.Path))
            {
                // the rotation's own order: what played to the left (the latest nearest), what the nexts play to the right
                var right = po.Upcoming.Where(inBar.Contains).Distinct().Where(p => p != po.Path).ToList();
                var placed = new HashSet<string>(right) { po.Path };
                var left = new List<string>(); // nearest first
                foreach (var p in Enumerable.Reverse(po.Played))
                    if (inBar.Contains(p) && placed.Add(p)) left.Add(p);
                // the rest (neither played lately nor still to come this cycle, or skipped): farther left, the cycle's order
                // walked back from what plays, then any the cycle doesn't hold
                var cycle = po.Cycle.Where(inBar.Contains).ToList();
                int at = Math.Max(0, cycle.IndexOf(po.Path));
                for (int k = 1; k <= cycle.Count; k++)
                {
                    var p = cycle[((at - k) % cycle.Count + cycle.Count) % cycle.Count];
                    if (placed.Add(p)) left.Add(p);
                }
                foreach (var p in barPaths)
                    if (placed.Add(p)) left.Add(p);
                left.Reverse();
                order = [.. left, po.Path, .. right];
                start = left.Count;
            }
            else if (mode == "shuffle")
            {
                // no rotation to ask: the ones played lately to the left (the latest nearest), the rest in the bar's order
                var left = barPaths.Where(p => p != cur && rank.ContainsKey(p)).OrderByDescending(p => rank[p]).ToList();
                List<string> playing = cur != null && inBar.Contains(cur) ? [cur] : [];
                order = [.. left, .. playing, .. barPaths.Where(p => p != cur && !rank.ContainsKey(p))];
                start = Math.Min(left.Count, order.Count - 1);
            }
            else
            {
                // no rotation to ask: the bar's own order, what plays where it is
                order = barPaths;
                start = Math.Max(0, cur != null ? barPaths.IndexOf(cur) : 0);
            }
        }
        else
        {
            mode = "library";
            order = shown.Select(i => i.VideoPath).ToList();
            // Guard: scripts/test-switcher.sh § "list: the screen Enter acts on" ("…a card hidden in the Library playing there")
            if (cur != null && (byPath.ContainsKey(cur) || Playable(cur, PlayerHelper.IsScenePath(cur), s)))
            {
                // the ones played lately to the left (the latest nearest), the rest of the library to the right
                order.Remove(cur);
                int played = order.TakeWhile(rank.ContainsKey).Count();
                order = [.. order.Take(played).Reverse(), cur, .. order.Skip(played)];
                start = played;
            }
        }
        var list = order.Select(IndexOf).ToList();
        // What Ctrl+Tab steps through: the list above first (the bar, named by what it was saved as, or the library),
        // then each saved playlist A to Z in its own order, opening on what plays when it holds it. The bar's own saved
        // playlist isn't listed twice: the bar is it, as it plays now. One with nothing playable is left out.
        // Guard: scripts/test-switcher.sh § list "the saved playlists after the bar"
        var playlists = new List<object> { new { name = barPaths.Count > 0 ? bar!.Name : null, mode, list, start } };
        foreach (var name in PlaylistService.ListNames())
        {
            if (barPaths.Count > 0 && name == bar!.Name) continue;
            if (PlaylistService.Load(name) is not { } saved) continue;
            var paths = saved.VideoPaths.Where(p => !string.IsNullOrEmpty(p) && Playable(p, PlayerHelper.IsScenePath(p), s))
                .Distinct().ToList();
            if (paths.Count == 0) continue;
            playlists.Add(new
            {
                name,
                mode = saved.Settings.Order == PlaylistOrder.Shuffle ? "shuffle" : "sequential",
                list = paths.Select(IndexOf).ToList(),
                start = Math.Max(0, cur != null ? paths.IndexOf(cur) : 0),
            });
        }
        var theme = ThemeService.Find(s.Theme) ?? ThemeService.Default;
        return new
        {
            mode,
            current = cur != null && index.TryGetValue(cur, out var ci) ? ci : (int?)null,
            start,
            list,
            playlists,
            items,
            // how many of `items` typing searches: the library by recent; any after it are the bar's alone
            library = shown.Count,
            hiddenUnread = hidden == null,
            look = new
            {
                theme,
                glows = s.Glows,
                motion = s.Morphs,
                // the chrome's translucency (the UI's .bg-live: "Live wallpaper behind all tabs")
                translucent = s.LiveWallpaperBehindAllTabs,
                background = new { mode = s.SwitcherBackground, blurPx = s.SwitcherBlurPx, dim = s.SwitcherDim },
            },
        };
    }

    // Enter on an item: a running rotation whose playlist (the bar) holds it plays on from it (the bar's play-from); anything
    // else plays alone (`apply`). null = it plays, else why not. A file gone since the list was made is refused here: the
    // player would only fail to load it later, with the switcher already closed (Guard: scripts/test-switcher.sh § pick).
    // A request with no path, or a relative one (it would name a file in serve's own folder), plays nothing (Guard: the
    // same § "/switcher/pick without a path", "…a relative path").
    // `playlist`: the saved playlist the switcher showed it in (Ctrl+Tab): that playlist goes into the bar and plays from it,
    // as the tray's Playlists plays one (Guard: the same § pick "…in a saved playlist"). The bar's own name, or none, is the
    // pick above, while the bar holds the card; a card the named bar doesn't hold goes to the saved playlist too, which
    // refuses it rather than playing it alone (Guard: the same § "…a card that isn't in that playlist").
    // `openedOn`: the screen the switcher opened on. Where it plays is the "Keybinds act on" rule (ScreenTarget.ForEnter):
    // every screen (all of them follow All again, as for any apply on All), or that one screen, the others left as they are.
    // Guard: the same § "pick: the screen it opened on"
    public static string? Pick(string? path, string? playlist = null, OpenedOn? openedOn = null)
    {
        if (string.IsNullOrEmpty(path) || !Path.IsPathRooted(path)) return "Give the wallpaper's absolute path.";
        if (!File.Exists(path) && !Directory.Exists(path))
            return $"\"{Path.GetFileName(path.TrimEnd('/'))}\" isn't there any more: it was moved or deleted.";
        if (ScreenTarget.ForEnter(openedOn) is var target && target != "all") return PickOn(target, path, playlist);
        var bar = PlaylistService.LoadCurrentState();
        // a playlist renamed since the list was read: its new name (PlaylistService.Resolve). Guard: scripts/test-saved-playlists.sh § switcher
        if (!string.IsNullOrEmpty(playlist)) playlist = PlaylistService.Resolve(playlist) ?? playlist;
        if (!string.IsNullOrEmpty(playlist) && (playlist != bar?.Name || !bar.VideoPaths.Contains(path)))
            return AppOps.PlayNamedPlaylist(playlist, from: path);
        int at = bar?.VideoPaths.IndexOf(path) ?? -1;
        if (at >= 0 && LiascapePlayerProgram.IsActive)
            return AppOps.PlayFrom(bar!.VideoPaths, at, bar.Settings) is { Length: > 0 } why ? why : null;
        return ApplyTo("all", path);
    }

    // Pick on one screen, with that screen's own wallpaper or rotation from here on. What it plays now decides what the
    // card continues: its own rotation, or All's while it follows All (the screen then goes on with that playlist by
    // itself, from the card; the other screens' rotation plays on).
    private static string? PickOn(string target, string path, string? playlist)
    {
        var shows = ScreenTarget.ShownBy(target, ScreensService.Load());
        var bar = PlaylistService.LoadState(shows);
        if (!string.IsNullOrEmpty(playlist) && (playlist != bar?.Name || !bar.VideoPaths.Contains(path)))
            return AppOps.PlayNamedPlaylist(playlist, from: path, target: target);
        int at = bar?.VideoPaths.IndexOf(path) ?? -1;
        if (at >= 0 && PlayerProgram.For(shows).IsActive) return AppOps.PlayInBar(bar!, at, target);
        return ApplyTo(target, path);
    }

    private static string? ApplyTo(string target, string path)
    {
        try { return ScreenOps.ApplyOn(target, path); }
        catch (InvalidOperationException e) { return e.Message; }
    }

    // The screen the switcher's window came up on, as the compositor names it (`wl_output`: the same words the player's own
    // outputs carry, so ScreenIdentity tells two identical monitors apart as the screen sync does).
    public sealed record OpenedOn(string? Connector, string? Make = null, string? Model = null, string? Description = null)
    {
        // `switcher-list` / `switcher-pick … --opened-on <json>`; one that doesn't parse names no screen
        public static OpenedOn? Parse(string? json)
        {
            if (string.IsNullOrEmpty(json)) return null;
            try { return JsonSerializer.Deserialize<OpenedOn>(json, new JsonSerializerOptions(JsonSerializerDefaults.Web)); }
            catch (JsonException) { return null; }
        }

        // `switcher-list --opened-on -`: the same as one line on stdin, once the switcher's window is on a screen. Bounded: a
        // compositor that never says which gets All's list, as its Enter plays on every screen.
        public static OpenedOn? FromStdin()
        {
            var line = System.Threading.Tasks.Task.Run(() => new StreamReader(Console.OpenStandardInput()).ReadLine());
            try { return line.Wait(TimeSpan.FromSeconds(3)) ? Parse(line.Result) : null; }
            catch (AggregateException) { return null; }
        }

        // null: no output named
        public SeenOutput? Seen() => string.IsNullOrEmpty(Connector) ? null
            : new SeenOutput(Connector, Make ?? "", Model ?? "",
                ScreenIdentity.SerialFrom(Description ?? "", Make ?? "", Model ?? "", Connector), 0, 0, 0, 0, 0, 0);
    }

    // Test seam: a script (LIASCAPE_TEST_SWITCHER_AFTER_READ, its path, run by `sh` as one argument) run once, right after the
    // list's read of the player, to step the rotation at the one moment another read would see another item. Never set
    // outside a test. Guard: scripts/test-switcher.sh § list "a rotation that steps while the list is made"
    private static int _seamRan;
    private static void AfterPlayerRead()
    {
        if (Environment.GetEnvironmentVariable("LIASCAPE_TEST_SWITCHER_AFTER_READ") is not { Length: > 0 } script
            || System.Threading.Interlocked.Exchange(ref _seamRan, 1) == 1) return;
        using var p = System.Diagnostics.Process.Start(new System.Diagnostics.ProcessStartInfo("sh") { ArgumentList = { script }, UseShellExecute = false });
        p?.WaitForExit(20000);
    }

    // What a pick could play at all: never a preset without its base or an unfinished download (Apply refuses those), never
    // a scene while "Play scenes" is off. A scene the player can't load still lists (asking the worker here would cost a
    // player start per open): Enter then says why.
    private static bool Playable(string path, bool scene, AppSettings s) =>
        (!scene || s.AllowScenes) && PlayerHelper.UnplayableReason(path) == null;

    private static string? Existing(string? p) => !string.IsNullOrEmpty(p) && File.Exists(p) ? p : null;

    private static Item ItemOf(LibraryItem i, Func<string, string?> widest)
    {
        return new(i.VideoPath, string.IsNullOrWhiteSpace(i.Title) ? Path.GetFileNameWithoutExtension(i.VideoPath.TrimEnd('/')) : i.Title,
            i.IsScene, i.WorkshopId,
            WithCard(new(i.IsScene ? null : widest(i.VideoPath), Existing(i.AnimatedThumbnailPath), Existing(i.ThumbnailPath)),
                i.IsScene ? null : i.VideoPath));
    }

    private static readonly string[] Pictures = [".png", ".jpg", ".jpeg", ".webp", ".gif"];
    private static Item ItemOf(string path, Func<string, string?> widest)
    {
        bool scene = PlayerHelper.IsScenePath(path), picture = Pictures.Contains(Path.GetExtension(path).ToLowerInvariant());
        return new(path, Path.GetFileNameWithoutExtension(path.TrimEnd('/')), scene, null,
            WithCard(new(scene || picture ? null : widest(path), null, picture && File.Exists(path) ? path : null),
                scene || picture ? null : path));
    }

    // The grid card's picture, as the Library shows one: the still when it is a JPEG or PNG, else a first frame of the GIF,
    // WebP or video the item has (its still, its gif, its clip, the video itself, in that order), from the Library's own
    // /still cache at the preview backfill's card width. Only a frame already made is named: one not made yet is
    // `FrameOf`, which the switcher's own workers ask of `switcher-still`, so a listing never waits on ffmpeg.
    // Guard: scripts/test-switcher.sh § drive "the grid: … shows its first frame"
    // A still smaller than its grid card gives way to a frame of the item's video, at the card's width (the switcher reads
    // the still's size: `stills.rs` `pick`), never a small preview enlarged. Guard: the same § drive "…sharp"
    private static Preview WithCard(Preview p, string? video)
    {
        static bool Decodable(string f) => Path.GetExtension(f).ToLowerInvariant() is ".jpg" or ".jpeg" or ".png";
        string? own = video != null && SceneFiles.IsVideo(video) ? Existing(video) : null;
        if (p.Still is { } still && Decodable(still))
        {
            if (own == null) return p with { Card = still };
            var frame = ServerHost.LocalStillFile(own, PreviewBackfill.CARD_STILL_W);
            return p with { Card = still, FrameOf = own, Frame = File.Exists(frame) ? frame : null };
        }
        string? src = p.Still ?? p.Anim ?? own ?? p.Clip;
        if (src == null) return p;
        var made = ServerHost.LocalStillFile(src, PreviewBackfill.CARD_STILL_W);
        return File.Exists(made) ? p with { Card = made, FrameOf = src, Frame = made } : p with { FrameOf = src };
    }

    // `switcher-still <file> [<width>]`: a first frame of `file` for a grid card, `width` px wide at most (the Library's
    // card width when 0; its own /still cache, made here when it isn't yet), the JPEG's path; null when none could be made.
    public static string? Still(string file, int width = 0)
    {
        if (!Path.IsPathRooted(file) || !File.Exists(file)) return null;
        int w = width <= 0 ? PreviewBackfill.CARD_STILL_W : Math.Clamp(width, 160, 3840);
        ServerHost.MakeLocalStill(file, w).GetAwaiter().GetResult();
        return Existing(ServerHost.LocalStillFile(file, w));
    }
}
