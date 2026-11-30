using System;
using System.Collections.Generic;
using System.IO;
using System.Linq;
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
    public sealed record Preview(string? Clip, string? Anim, string? Still);
    public sealed record Item(string Path, string Title, bool Scene, string? WorkshopId, Preview Preview);

    // What the list shows (docs/decisions.md § "Open the quick switcher as its own small layer-shell client"):
    //   - the playlist bar holds items: them, in the bar's order when it is sequential, rotated so what plays comes first;
    //     by recent when it shuffles (the recently played ones newest first, then the rest in the bar's order);
    //   - else the library by recent (the recently played ones newest first, then the newest added).
    // `start` is the item after what plays, as Alt+Tab starts: open and Enter is "the next one" (sequential) or "the one
    // before" (by recent). `items` is the whole library besides (typing searches its first `library`), the list's
    // indexes into it.
    public static object List()
    {
        var s = SettingsService.Load();
        var hidden = HiddenItems.Load().Library;
        var cur = LiascapePlayerMedia.CurrentPathOrLast();
        var recent = RecentWallpapers.Load();
        // what plays now heads "recent" even when no backend noted it (the player's own rotation with the app closed)
        if (cur != null) { recent.Remove(cur); recent.Insert(0, cur); }
        var rank = new Dictionary<string, int>();
        for (int i = 0; i < recent.Count; i++) rank.TryAdd(recent[i], i);

        var lib = LibraryService.LoadAll()
            .Where(i => !string.IsNullOrEmpty(i.VideoPath) && Playable(i.VideoPath, i.IsScene, s))
            .GroupBy(i => i.VideoPath).Select(g => g.First())
            .ToList();
        var byPath = lib.ToDictionary(i => i.VideoPath);
        // the library by recent: the search's corpus and the list without a playlist (hidden cards stay out of both, as the
        // Library hides them)
        var shown = lib.Where(i => !hidden.ContainsKey(i.VideoPath))
            .OrderBy(i => rank.TryGetValue(i.VideoPath, out var r) ? r : int.MaxValue)
            .ThenByDescending(i => i.AddedAt)
            .ThenBy(i => i.Title, StringComparer.OrdinalIgnoreCase)
            .ToList();

        var widest = ClipStore.WidestFiles();
        var items = shown.Select(i => ItemOf(i, widest)).ToList();
        var index = new Dictionary<string, int>();
        for (int i = 0; i < items.Count; i++) index[items[i].Path] = i;
        int IndexOf(string path)
        {
            if (index.TryGetValue(path, out var i)) return i;
            // a bar item the search doesn't list (hidden in the Library, or outside it): in the list all the same
            var item = byPath.TryGetValue(path, out var li) ? ItemOf(li, widest) : ItemOf(path, widest);
            items.Add(item);
            return index[path] = items.Count - 1;
        }

        var bar = PlaylistService.LoadCurrentState();
        var barPaths = (bar?.VideoPaths ?? []).Where(p => !string.IsNullOrEmpty(p) && Playable(p, PlayerHelper.IsScenePath(p), s))
            .Distinct().ToList();
        string mode;
        List<string> order;
        if (barPaths.Count > 0 && bar!.Settings.Order == PlaylistOrder.Shuffle)
        {
            mode = "shuffle";
            order = barPaths.Select((p, i) => (p, i)).OrderBy(x => rank.TryGetValue(x.p, out var r) ? r : int.MaxValue).ThenBy(x => x.i)
                .Select(x => x.p).ToList();
        }
        else if (barPaths.Count > 0)
        {
            mode = "sequential";
            int at = cur != null ? barPaths.IndexOf(cur) : -1;
            order = at <= 0 ? barPaths : [.. barPaths.Skip(at), .. barPaths.Take(at)];
        }
        else
        {
            mode = "library";
            order = shown.Select(i => i.VideoPath).ToList();
        }
        var list = order.Select(IndexOf).ToList();
        int start = list.Count > 1 && cur != null && order[0] == cur ? 1 : 0;
        var theme = ThemeService.Find(s.Theme) ?? ThemeService.Default;
        return new
        {
            mode,
            current = cur != null && index.TryGetValue(cur, out var ci) ? ci : (int?)null,
            start,
            list,
            items,
            // how many of `items` typing searches: the library by recent; any after it are the bar's alone
            library = shown.Count,
            look = new
            {
                theme,
                glows = s.Glows,
                motion = s.Morphs,
                // the chrome's translucency (the UI's .bg-live: "Live wallpaper behind all tabs")
                translucent = s.LiveWallpaperBehindAllTabs,
            },
        };
    }

    // Enter on an item: a running rotation whose playlist (the bar) holds it plays on from it (the bar's play-from); anything
    // else plays alone (`apply`). null = it plays, else why not. A file gone since the list was made is refused here: the
    // player would only fail to load it later, with the switcher already closed (Guard: scripts/test-switcher.sh § pick).
    // A request with no path, or a relative one (it would name a file in serve's own folder), plays nothing (Guard: the
    // same § "/switcher/pick without a path", "…a relative path").
    public static string? Pick(string? path)
    {
        if (string.IsNullOrEmpty(path) || !Path.IsPathRooted(path)) return "Give the wallpaper's absolute path.";
        if (!File.Exists(path) && !Directory.Exists(path))
            return $"\"{Path.GetFileName(path.TrimEnd('/'))}\" isn't there any more: it was moved or deleted.";
        var bar = PlaylistService.LoadCurrentState();
        int at = bar?.VideoPaths.IndexOf(path) ?? -1;
        if (at >= 0 && LiascapePlayerProgram.IsActive)
            return AppOps.PlayFrom(bar!.VideoPaths, at, bar.Settings) is { Length: > 0 } why ? why : null;
        return AppOps.ApplyOne(path);
    }

    // What a pick could play at all: never a preset without its base or an unfinished download (Apply refuses those), never
    // a scene while "Play scenes" is off. A scene the player can't load still lists (asking the worker here would cost a
    // player start per open): Enter then says why.
    private static bool Playable(string path, bool scene, AppSettings s) =>
        (!scene || s.AllowScenes) && PlayerHelper.UnplayableReason(path) == null;

    private static Item ItemOf(LibraryItem i, Func<string, string?> widest)
    {
        string? Existing(string? p) => !string.IsNullOrEmpty(p) && File.Exists(p) ? p : null;
        return new(i.VideoPath, string.IsNullOrWhiteSpace(i.Title) ? Path.GetFileNameWithoutExtension(i.VideoPath.TrimEnd('/')) : i.Title,
            i.IsScene, i.WorkshopId,
            new(i.IsScene ? null : widest(i.VideoPath), Existing(i.AnimatedThumbnailPath), Existing(i.ThumbnailPath)));
    }

    private static readonly string[] Pictures = [".png", ".jpg", ".jpeg", ".webp", ".gif"];
    private static Item ItemOf(string path, Func<string, string?> widest)
    {
        bool scene = PlayerHelper.IsScenePath(path), picture = Pictures.Contains(Path.GetExtension(path).ToLowerInvariant());
        return new(path, Path.GetFileNameWithoutExtension(path.TrimEnd('/')), scene, null,
            new(scene || picture ? null : widest(path), null, picture && File.Exists(path) ? path : null));
    }
}
