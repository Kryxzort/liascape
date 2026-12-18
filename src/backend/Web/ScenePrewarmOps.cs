using System;
using System.Collections.Generic;
using System.Linq;
using System.Threading.Tasks;
using Liascape.Helpers;
using Liascape.Models;
using Liascape.Player;

namespace Liascape.Web;

// Scenes built ahead of their first apply (docs/player/modules/scene-worker.md § The prewarm). A scene's first load pays for
// all its shader work, about twice a warm load on large scenes; the player's prewarm does that work hidden, but on its own it
// only asks for its rotations' scenes. This asks `scene.prewarm` for the scenes a user picks from the Library:
//   - each scene as it lands: a download, a preset's base, a folder import, a watched folder's new item, the WE sync;
//   - at every player process the backend meets (its first answer, a restart: a driver or core update brings one), the
//     library's newest LibraryMax scenes, newest first.
// The player builds each once per run, only while nothing competes with it, and yields it to any apply; one whose caches are
// warm already (its warm mark) costs it a process start. Never spawns a player (a request doesn't), never runs on a request
// thread, and stays out of the command queue: it changes nothing that plays. Asks for nothing while scenes can't play, nor
// for what a rotation would skip (a crashed scene, a preset without its base, an unfinished download).
// Guard: scripts/test-liascape-player-adapter.sh § "scenes built ahead".
public static class ScenePrewarmOps
{
    // The library pass's bound: NVIDIA's shader disk cache has a size cap, and a pass over a large library could push the
    // playing rotation's programs out of it. A hundred large scenes take about 60 MB of it.
    public const int LibraryMax = 100;

    private static readonly object _lock = new();
    private static readonly List<(string Path, string Why)> _queue = new();
    private static readonly HashSet<string> _queued = new(StringComparer.Ordinal);
    private static bool _running;
    // what the player process of `_sentGen` was asked for: it builds each once per run, so asking it again is a no-op
    private static readonly HashSet<string> _sent = new(StringComparer.Ordinal);
    private static int _sentGen = -1;
    private static LiascapePlayerClient? _hooked;

    // serve only (a CLI run is gone before a prewarm would run): before the first request reaches the player.
    public static void Watch()
    {
        var c = LiascapePlayerClient.Shared;
        lock (_lock)
        {
            if (ReferenceEquals(c, _hooked)) return;
            c.NewProcess += () => Library("a player process");
            _hooked = c;
        }
        if (c.PlayerPid != null) Library("backend start");
    }

    // The library's newest scenes (LibraryMax), off the caller's thread.
    public static void Library(string why) => _ = Task.Run(() =>
    {
        try
        {
            Ask(LibraryService.LoadAll().Where(i => i.IsScene).OrderByDescending(i => i.AddedAt).Take(LibraryMax)
                .Select(i => i.VideoPath).ToList(), why);
        }
        catch (Exception e) { LiascapePlayerClient.Log($"scene prewarm: {why} failed: {e.Message}"); }
    });

    // Items that just landed; the scenes among them are asked for, off the caller's thread.
    public static void Items(IEnumerable<LibraryItem?> items, string why) =>
        Paths(items.Where(i => i is { IsScene: true }).Select(i => i!.VideoPath), why);

    // Library paths that just landed (the WE sync's): the scenes among them, off the caller's thread.
    public static void Paths(IEnumerable<string> paths, string why)
    {
        var scenes = paths.Where(PlayerHelper.IsScenePath).ToList();
        if (scenes.Count == 0) return;
        _ = Task.Run(() =>
        {
            try { Ask(scenes, why); }
            catch (Exception e) { LiascapePlayerClient.Log($"scene prewarm: {why} failed: {e.Message}"); }
        });
    }

    private static void Ask(List<string> paths, string why)
    {
        var c = LiascapePlayerClient.Shared;
        // no player: the first one the backend meets asks for the library itself
        if (paths.Count == 0 || !c.SocketExists || !PlayerStatus.ScenesPlayable(SettingsService.Load())) return;
        bool start = false;
        lock (_lock)
        {
            foreach (var p in paths)
            {
                if (PlayerHelper.SkippedForRotation(p, true)) continue;
                if (_queued.Add(p)) _queue.Add((p, why));
            }
            if (_queue.Count > 0 && !_running) { _running = true; start = true; }
        }
        if (start) _ = Task.Run(Run);
    }

    // One request at a time: a switch waits behind at most one quick round trip.
    private static void Run()
    {
        int asked = 0;
        string why = "";
        while (true)
        {
            string path;
            lock (_lock)
            {
                if (_queue.Count == 0)
                {
                    _running = false;
                    if (asked > 0) LiascapePlayerClient.Log($"scene prewarm: asked the player to build {asked} scene(s) ahead ({why})");
                    return;
                }
                (path, why) = _queue[0];
                _queue.RemoveAt(0);
                _queued.Remove(path);
            }
            var c = LiascapePlayerClient.Shared;
            int gen = c.Generation;
            lock (_lock)
            {
                if (gen != _sentGen) { _sent.Clear(); _sentGen = gen; }
                if (_sent.Contains(path)) continue;
            }
            // the scene as its source would load it: a preset over its base's folder, the item's user properties
            var props = LiascapePlayerMedia.SourceProps(path, SettingsService.Load());
            var args = new Dictionary<string, object?> { ["path"] = path };
            foreach (var k in new[] { "scene_dir", "scene_props" })
                if (props.TryGetValue(k, out var v) && v != null) args[k] = v;
            try
            {
                c.Call("scene.prewarm", args, LiascapePlayerClient.QuickMs);
                lock (_lock) if (c.Generation == gen) _sent.Add(path);
                asked++;
            }
            catch (LiascapePlayerException e) when (e.Code is not ("io" or "timeout" or "busy" or "no_such_verb"))
            {
                LiascapePlayerClient.Log($"scene prewarm: {System.IO.Path.GetFileName(path.TrimEnd('/'))} refused — {e}");
            }
            catch (LiascapePlayerException e)
            {
                // gone, stalled, its run's pool full, an older player without the verb: the rest waits for the next player
                // process (or the next landing)
                LiascapePlayerClient.Log($"scene prewarm: stopped at {System.IO.Path.GetFileName(path.TrimEnd('/'))} — {e}");
                lock (_lock) { _queue.Clear(); _queued.Clear(); _running = false; }
                return;
            }
        }
    }
}
