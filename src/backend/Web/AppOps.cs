using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.Globalization;
using System.IO;
using System.Linq;
using System.Threading;
using System.Threading.Tasks;
using Liascape.Helpers;
using Liascape.Models;
using Liascape.Player;
using Liascape.Scrapers;

namespace Liascape.Web;

// Backend orchestration for the play / download / trash flows, callable from the API endpoints.
public static class AppOps
{
    // FromPlaylist: the trashed items' (path, index) in the playlist, so an undo puts them back. `Hidden`: a Hide instead of a
    // trash (Helpers/HiddenItems.cs: the scope and the keys it newly hid, with their titles; the other fields empty): the same
    // Undo brings the cards back, as it does a removal. Guard: scripts/test-hidden.sh § undo
    private sealed record HideUndo(string Scope, List<(string Key, string? Title)> Keys);
    // `Playlist`: a saved playlist's delete (its name, the trash file that keeps it, the bars that were saved as it: "all"
    // and / or screens' ids, the key its resume points wait under). Guard: scripts/test-saved-playlists.sh § delete, § screens
    private sealed record PlaylistUndo(string Name, string KeptFile, IReadOnlyList<string> Bars, string PointKey);
    // "Same everywhere" chosen for a wallpaper whose values differed: what it had (LibraryService.ScreenChoice)
    private sealed record ScreensUndo(string Path, string Title, LibraryService.ScreenChoice Was);
    // `FromScreens`: each screen's own bar's removals (its id → the paths and where they were). `Tried`: an Undo of it left
    // these items in the trash (StepLeft)
    private sealed record UndoBatch(string BatchDir, List<LibraryItem> Items, List<(string Path, int Index)> FromPlaylist, HideUndo? Hidden = null,
        Dictionary<string, List<(string Path, int Index)>>? FromScreens = null, PlaylistUndo? Playlist = null, bool Tried = false, ScreensUndo? Screens = null);
    private static readonly List<UndoBatch> _undo = new();
    private static readonly object _undoLock = new();
    // grows with every change of the stack, so a page tells which of two counts is the newer whatever order they arrive in
    // (app/ui/src/store/index.ts `undoOf`). It starts at the machine's uptime in ms: a restarted backend's first count is newer
    // than any the one before gave an open page.
    private static long _undoVersion = Environment.TickCount64;

    // ---- effective playlist settings (override-global vs global) ----
    private static int EffInterval(AppSettings s, PlaylistSettings p) =>
        p.OverrideGlobalSettings ? p.IntervalSeconds : s.GlobalIntervalSeconds;
    private static bool EffAdvance(AppSettings s, PlaylistSettings p) =>
        p.OverrideGlobalSettings ? p.SwitchWhenVideoEnds : s.GlobalSwitchWhenVideoEnds;

    // `paths` are already in the desired order (the UI sends the current playlist bar order).
    // `persistPaths` = what to save as the current playlist state when it differs from what plays (a trash playing on
    // from the session's own survivors keeps the playlist bar's).
    // `name`: the playlist the list is saved as; absent, the bar keeps the name it has.
    // `target`: "all" (every screen follows All again: the most recent action wins) or a screen's id (its own playlist,
    // `prog:<id>`, its own bar `playlist_state.<id>.json`; the others play on). Guard: adapter IT § "screens: a playlist per screen"
    public static string PlayPlaylist(List<string> paths, PlaylistSettings ps, List<string>? persistPaths = null,
        int? playFrom = null, string target = "all", string? listOf = null, string? name = null)
    {
        if (paths.Count == 0) return "Playlist is empty";
        // only scenes, and the target plays none (its screen's scenes off; All while a follower has them off): why
        // Guard: adapter IT § "screens: per-screen settings live"
        if (paths.All(PlayerHelper.IsScenePath) && ScreenOps.PlayRefusal(target, paths[0]) is string noScenes) return noScenes;
        if (target != "all") return PlayOnScreen(target, paths, ps, persistPaths, playFrom, listOf, name);
        // a playlist of presets that can't play (their base gone) plays nothing: say why rather than leave the screen as
        // it was with no word. Guard: scripts/test-liascape-player-adapter.sh § presets
        // (a Workshop download Steam left empty too: test-item-actions.sh § incomplete)
        if (paths.All(p => PlayerHelper.UnplayableReason(p) != null)) return PlayerHelper.UnplayableReason(paths[0])!;
        // Persist what's actually playing as the current playlist state. TransitionService.CurrentConfig()
        // (the transition/crossfade gate) reads playlist_state.json — without this, /playlist/play only
        // saved LastSession, so the state stayed stale and scene switches never transitioned/crossfaded.
        // Only once it is known to load: a refused list's settings in the bar would go to the rotation that plays on, at the
        // player's next restart (PlayerProgram.AsSaved). Guard: player-selftest RestartedSettingsAssertions
        void Persist()
        {
            try { SaveSent("all", was => new CustomPlaylist { VideoPaths = persistPaths ?? paths, Settings = ps, Name = name ?? was?.Name ?? "" }); }
            catch { }
        }
        // Before the player has the program: one it holds while a single wallpaper is the saved session was replaced by it
        // (PlayerProgram.Replaced). Guard: player-selftest ReplacedRotationAssertions
        void SaveSession() => SettingsService.Update(x => x.LastSession = new LastSession { Paths = paths, Playlist = true });
        var s = SettingsService.Load();
        bool shuffle = ps.Order == PlaylistOrder.Shuffle;
        int interval = EffInterval(s, ps);   // advance-on-end: the minimum play time; else the timer

        if (PlayerStatus.MissingReason() is string missing) return missing;
        // the player's program — the bar's order (the player shuffles), the playlist's "When the
        // playlist starts again" (§ Playlist start: Start over / Resume), its identity = the bar's saved name
        bool adv = EffAdvance(s, ps);
        if (!adv && interval == 0 && paths.Count > 1) return "Set an interval greater than 0 to use timed playlists";
        // nothing in it can play (scenes off and every item a scene, …): refused with why, what plays is left alone and the
        // session isn't saved. Guard: scripts/test-liascape-player-adapter.sh § "a playlist with nothing playable"
        // every screen follows All again (their own programs end) once it is known to load, before it loads; what each allows
        // counts from the load on, a scene skipped from the first item. Guard: adapter IT § "screens: what plays across
        // replugs, restarts and screens out of use" ("a Play of [scene, a] on All")
        if (PlayerHelper.LoadProgram(paths, s, ps, shuffle, interval, adv, from: playFrom != null ? "index" : null, index: playFrom ?? 0,
                key: LiascapePlayerProgram.KeyOf(name ?? PlaylistService.LoadCurrentState()?.Name), beforeLoad: () => { Persist(); SaveSession(); ScreenOps.RejoinAll(); },
                screens: ScreenOps.AfterRejoin(ScreensService.Load())) == null)
            return PlayerHelper.NoPlayableInPlaylist;
        return "";
    }

    // A screen's own playlist: the same checks and program as All's, on `prog:<id>`; the screen is saved own (its session =
    // the playlist) and its sync queued before the load, so the program's outputs alias holds it.
    // `listOf`: whose bar the list was taken from: "all" for a screen following All, which was shown All's. Its own copy goes on
    // under that bar's name; any other list keeps the name its own bar has, given one just before or not.
    // Guard: adapter IT § "screens: a saved playlist renamed and deleted"
    private static string PlayOnScreen(string id, List<string> paths, PlaylistSettings ps, List<string>? persistPaths, int? playFrom, string? listOf, string? name)
    {
        if (ScreenOps.OwnRefusal(id) is string refused) return refused;
        if (paths.All(p => PlayerHelper.UnplayableReason(p) != null)) return PlayerHelper.UnplayableReason(paths[0])!;
        if (PlayerStatus.MissingReason() is string missing) return missing;
        var s = SettingsService.Load();
        int interval = EffInterval(s, ps);
        bool adv = EffAdvance(s, ps);
        if (!adv && interval == 0 && paths.Count > 1) return "Set an interval greater than 0 to use timed playlists";
        name ??= PlaylistService.LoadState(listOf == "all" ? "all" : id)?.Name ?? "";
        void MakeOwn()
        {
            try { SaveSent(id, _ => new CustomPlaylist { VideoPaths = persistPaths ?? paths, Settings = ps, Name = name }); } // as Persist above
            catch { }
            ScreensService.Update(f =>
            {
                if (f.Screens.FirstOrDefault(x => x.Id == id) is not { } sc) return;
                sc.Follow = false;
                sc.Session = new LastSession { Paths = paths, Playlist = true };
            });
            LiascapePlayerMedia.ForgetScreenIntent(id);
            _ = LiascapePlayerScreens.Sync(switchFollows: true);
        }
        if (PlayerHelper.LoadProgram(paths, s, ps, ps.Order == PlaylistOrder.Shuffle, interval, adv, from: playFrom != null ? "index" : null,
                index: playFrom ?? 0, key: LiascapePlayerProgram.KeyOf(name, id), target: id, beforeLoad: MakeOwn) == null)
            return PlayerHelper.NoPlayableInPlaylist;
        LiascapePlayerScreens.Announce();
        return "";
    }

    // Clicked path plays first, the rest follow (shuffled if shuffle).
    public static string PlayFrom(List<string> paths, int startIndex, PlaylistSettings ps, string target = "all", string? listOf = null, string? name = null)
    {
        if (paths.Count == 0 || startIndex < 0 || startIndex >= paths.Count || string.IsNullOrEmpty(paths[startIndex])) return "bad index";
        // the clicked item is a preset that can't play: refused with its reason, as /apply is, never quietly the item
        // after it. Guard: scripts/test-liascape-player-adapter.sh § presets
        if (PlayerHelper.UnplayableReason(paths[startIndex]) is string why) return why;
        if (ScreenOps.PlayRefusal(target, paths[startIndex]) is string noScene) return noScene;
        // the program plays from that item (`from: index` — an explicit play-from beats the start setting) in the
        // playlist's own order; the player shuffles the rest of a shuffled cycle
        return PlayPlaylist(paths, ps, playFrom: startIndex, target: target, listOf: listOf, name: name);
    }

    // animated preview in an acquired workshop folder (preview.gif/webp), if any
    private static string? ResolveLocalAnimatedPreview(string dir)
    {
        foreach (var ext in new[] { ".gif", ".webp" })
        {
            string f = System.IO.Path.Combine(dir, "preview" + ext);
            if (System.IO.File.Exists(f)) return f;
        }
        return null;
    }

    // Reveal the real media in the file manager. Scene → CopiedSceneDir or <WE>/<workshopId>;
    // video → resolve the symlink → reveal the file.
    // A crashed scene made playable again: the index mark cleared (LibraryService.ClearCrashed), a running rotation's skip
    // flag lifted (the player drops its own broken mark with it: docs/player/modules/programs.md), every page told.
    public static bool ClearCrash(string? path)
    {
        if (string.IsNullOrEmpty(path) || !LibraryService.ClearCrashed(path)) return false;
        LiascapePlayerProgram.PushItem(path);
        EventBus.ItemChanged(path, (nameof(LibraryItem.HasCrashed), false));
        return true;
    }

    // Settings → Housekeeping's "Clear crash marks": every marked item through ClearCrash, so each one's skip flag and page
    // event follow as for the sidebar's Clear. Returns how many it cleared.
    public static int ClearAllCrashes() =>
        LibraryService.LoadAll().Where(i => i.HasCrashed).Count(i => ClearCrash(i.VideoPath));

    // The resolved file (ApiSecurity.OpenableMedia) handed to xdg-open — the desktop's default app for its type. False = refused.
    public static bool OpenMedia(string? path)
    {
        if (ApiSecurity.OpenableMedia(path) is not { } real) return false;
        try { Process.Start(new ProcessStartInfo("xdg-open") { ArgumentList = { real }, UseShellExecute = false })?.Dispose(); } catch { }
        return true;
    }

    private static string? LinkedFolder(string path)
    { try { return Directory.ResolveLinkTarget(path, returnFinalTarget: true) is { Exists: true } t ? t.FullName : null; } catch { return null; } }

    public static void RevealLibraryItem(string path, bool isScene, string? workshopId, string? copiedSceneDir)
    {
        string? dir = null, filePath = null;
        if (isScene)
        {
            if (!string.IsNullOrEmpty(copiedSceneDir) && Directory.Exists(copiedSceneDir)) dir = copiedSceneDir;
            // a library item: where its link points, which may be another Steam library than the setting's
            else if (LinkedFolder(path) is { } at) dir = at;
            else if (!string.IsNullOrEmpty(workshopId))
            {
                var wePath = SettingsService.Load().WorkshopFolder;
                if (!string.IsNullOrEmpty(wePath)) dir = Path.Combine(wePath, workshopId);
            }
        }
        if (dir == null)
        {
            string real = path;
            try { var t = File.ResolveLinkTarget(path, returnFinalTarget: true); if (t != null) real = t.FullName; } catch { }
            filePath = real;
            dir = Path.GetDirectoryName(real);
        }
        if (string.IsNullOrEmpty(dir) || !Directory.Exists(dir)) return;
        if (filePath != null && File.Exists(filePath) && TryShowItem(filePath)) return;
        try { Process.Start(new ProcessStartInfo("xdg-open") { ArgumentList = { dir }, UseShellExecute = false }); } catch { }
    }

    // dbus FileManager1.ShowItems — highlights the file in the file manager (vs just opening the dir).
    private static bool TryShowItem(string path)
    {
        try
        {
            string uri = new Uri(path).AbsoluteUri;
            var psi = new ProcessStartInfo("dbus-send") { UseShellExecute = false, RedirectStandardOutput = true, RedirectStandardError = true };
            foreach (var a in new[] { "--session", "--dest=org.freedesktop.FileManager1", "--type=method_call",
                "/org/freedesktop/FileManager1", "org.freedesktop.FileManager1.ShowItems", $"array:string:{uri}", "string:" })
                psi.ArgumentList.Add(a);
            using var proc = Process.Start(psi);
            proc?.WaitForExit(2000);
            return proc?.ExitCode == 0;
        }
        catch { return false; }
    }

    // ---- scene user properties (the card settings modal's "Scene properties"; .claude/rules/backend/library.md) ----
    private static bool IsSceneItem(string path) =>
        !string.IsNullOrEmpty(path) && PlayerHelper.IsScenePath(path) && Directory.Exists(path);

    // GET /library/scene-props: the scene's properties in display order, each with its effective value, default,
    // whether it's overridden and visible (its `condition` over the effective values). A change reaches the playing
    // scene at once. `place` (a wallpaper set per screen; "all" or a screen's id): as it plays there, `overridden` where it
    // has a value of its own there. Guard: scripts/test-liascape-player-adapter.sh § Phase 2 ("GET /library/scene-props")
    public static ScenePropsAnswer SceneProps(string path, string? place = null)
    {
        if (!IsSceneItem(path)) return new(path, []);
        var m = LibraryStore.GetMeta(path);
        if (place == null) return new(path, SceneProperties.Describe(path, m?.SceneProps));
        var own = m?.Screens?.GetValueOrDefault(place)?.SceneProps;
        return new(path, SceneProperties.Describe(path, m?.At(place).SceneProps)
            .Select(r => r with { overridden = own?.ContainsKey(r.name) ?? false }).ToList());
    }
    [ApiShape] public sealed record ScenePropsAnswer(string path, List<SceneProperties.PropRow> props);

    // POST /library/scene-props: save (field-level, the index lock), then live. Returns an error or null.
    public static string? SetSceneProp(ServerHost.ScenePropReq r, string? client = null)
    {
        if (!IsSceneItem(r.Path)) return "not a scene item folder";
        string? Save() =>
            r.Name == null ? r.Reset ? LibraryService.SaveSceneProp(r.Path, null, null, r.Place) : "name (or reset) required"
            : r.Reset ? LibraryService.SaveSceneProp(r.Path, r.Name, null, r.Place)
            : r.Value is not { } v || v.ValueKind == System.Text.Json.JsonValueKind.Undefined ? "value required (or reset: true)"
            : SceneProperties.Find(r.Path, r.Name) is { Type: "scenetexture" } tex ? SetSceneFile(r.Path, tex, v, r.Place)
            : LibraryService.SaveSceneProp(r.Path, r.Name, v, r.Place);
        string? err = "not saved";
        List<string> taken = [];
        LiascapePlayerMedia.HoldSceneSound(r.Path); // no pass plays a sound the change turns on or up before its loudness is known
        try
        {
            // a picture slot picked again or reset, or a reset of every property: the copies it takes out of the entry go too. The
            // entry is read again for that: a save that wasn't written, or a library that is away by then, took none out
            if (r.Name == null || SceneProperties.Find(r.Path, r.Name) is { Type: "scenetexture" })
                lock (SceneFiles.Gate)
                {
                    var had = SceneFiles.Named(LibraryStore.GetMeta(r.Path), r.Name, r.Place);
                    err = Save();
                    if (err == null && LibraryStore.GetMeta(r.Path) is { } now) taken = had.Except(SceneFiles.Named(now)).ToList();
                }
            else err = Save();
        }
        finally { if (err != null) LiascapePlayerMedia.DropSceneSound(r.Path); }
        if (err == null)
        {
            // live: its picture at once, its sound once its loudness is re-planned
            PlayerHelper.ApplyScenePropsLive(r.Path, place: r.Place, held: true, name: r.Name);
            BroadcastValues(r.Path, client);
            SceneFiles.Release(taken);
        }
        return err;
    }

    // A picture slot's value: a path the user picked (anywhere on the PC) is copied into Liascape's own folder first
    // (`SceneFiles.Take`: why it can't go in the slot otherwise) and that copy is saved; "", the slot's default (the scene's
    // own too, under a preset's) or a copy this item has already are saved as they are; another item's copy, picked in the
    // file dialog, is copied again: no two items share one. Under `SceneFiles.Gate`.
    // Guard: scripts/test-presets.sh § 2 picked files
    private static string? SetSceneFile(string path, SceneProp p, System.Text.Json.JsonElement v, string? place)
    {
        lock (SceneFiles.Gate)
        {
            if (v.ValueKind != System.Text.Json.JsonValueKind.String || v.GetString() is not { } picked || picked.Length == 0
                || (SceneFiles.IsStored(picked) && SceneFiles.Named(LibraryStore.GetMeta(path)).Contains(picked))
                || SceneProperties.SameValue(p, System.Text.Json.Nodes.JsonValue.Create(picked), p.Default)
                || SceneProperties.SameValue(p, System.Text.Json.Nodes.JsonValue.Create(picked), p.SceneDefault))
                return LibraryService.SaveSceneProp(path, p.Name, v, place);
            var (copy, why) = SceneFiles.Take(picked, p.TakesVideo);
            if (copy == null) return $"{p.Name}: {why}";
            var err = LibraryService.SaveSceneProp(path, p.Name, System.Text.Json.JsonSerializer.SerializeToElement(copy), place);
            if (err != null) { try { Directory.Delete(Path.GetDirectoryName(copy)!, recursive: true); } catch { } }
            return err;
        }
    }

    // POST /library/scene-props/preview: the drag twin — this value on the item's live source(s), nothing saved.
    public static string? PreviewSceneProp(ServerHost.ScenePropReq r)
    {
        if (!IsSceneItem(r.Path)) return "not a scene item folder";
        if (r.Name == null || r.Value is not { } v) return "name and value required";
        if (SceneProperties.Find(r.Path, r.Name) is not { } p) return $"{r.Name}: no such property in this scene's project.json";
        if (SceneProperties.Coerce(p, v).Error is string e) return e;
        PlayerHelper.ApplyScenePropsLive(r.Path, new Dictionary<string, System.Text.Json.JsonElement> { [r.Name] = v }, r.Place);
        return null;
    }

    // ---- a wallpaper's own values set per screen (LibMeta.Screens) ----
    // POST /library/per-screen: the sidebar's choice. "Same everywhere" that throws values away is a step on the Undo
    // stack. null = the index can't be read, nothing saved. Guard: adapter IT § screens: a wallpaper set per screen
    public static ServerHost.PerScreenAnswer? SetPerScreen(string path, bool on)
    {
        bool lost = false;
        lock (SceneFiles.Gate) // a picked picture of a value thrown away stays for the Undo: no release between the two
        lock (_undoLock)
        {
            if (!LibraryService.SetPerScreen(path, on, out var was)) return null;
            if (was != null)
            {
                lost = true;
                var title = LibraryService.LoadAll().FirstOrDefault(i => i.VideoPath == path)?.Title ?? Path.GetFileNameWithoutExtension(path.TrimEnd('/'));
                _undo.Add(new UndoBatch("", [], [], Screens: new ScreensUndo(path, title, was)));
                _undoVersion++;
            }
        }
        if (!on) ScreensChanged(path); // turned on, it plays as it did
        else BroadcastValues(path);
        var m = LibraryStore.GetMeta(path);
        return new(m?.Volume, m?.Speed, LibraryService.OnScreens(m), lost, UndoDepth());
    }

    private static void ScreensChanged(string path)
    {
        PlayerHelper.ApplyOverrideLive(path);
        if (IsSceneItem(path)) PlayerHelper.ApplyScenePropsLive(path);
        BroadcastValues(path);
    }

    // the item's own values, for every page but the one (`client`) whose save changed them
    public static void BroadcastValues(string path, string? client = null)
    {
        var m = LibraryStore.GetMeta(path);
        EventBus.ItemChangedBy(client, path, (nameof(LibraryItem.VolumeOverride), m?.Volume), (nameof(LibraryItem.SpeedOverride), m?.Speed),
            (nameof(LibraryItem.Screens), LibraryService.OnScreens(m)), (nameof(LibraryItem.ScenePropsVersion), LibraryService.ScenePropsVersionOf(m)));
    }

    // the scene properties an Undo may bring back: the pictures they name stay (SceneFiles.Release)
    internal static List<System.Text.Json.JsonElement> UndoSceneProps()
    {
        lock (_undoLock)
            return _undo.Where(b => b.Screens != null)
                .SelectMany(b => b.Screens!.Was.Screens.Values.Select(v => v.SceneProps).Append(b.Screens.Was.SceneProps))
                .SelectMany(d => d?.Values.ToList() ?? []).ToList();
    }

    // ffprobe the video length in seconds; 0 = it can't be read, or not in time (a sleeping drive takes seconds to answer)
    public static async Task<double> GetDurationSecondsAsync(string path, CancellationToken ct)
    {
        var probe = await ChildProcess.RunAsync("ffprobe",
            ["-v", "error", "-show_entries", "format=duration", "-of", "default=noprint_wrappers=1:nokey=1", path],
            TimeSpan.FromSeconds(15), ct);
        return double.TryParse(probe.Out.Trim(), NumberStyles.Float, CultureInfo.InvariantCulture, out double s) ? s : 0;
    }

    // Web-source download OR workshop acquire (the download mode's way) then import into the library. `oneOff` (a Workshop item's
    // "Download without subscribing"): WorkshopDownloader.AcquireOneOffAsync by the download mode's own route, the library's own
    // workshop/<id> copy, and a queued unsubscribe of it stays queued (the copy is the library's own, not a subscription's); a
    // subscription the route made only to fetch it is let go once the copy is made (or the import failed).
    // `library`: the source's library folder (IBrowseSource.Library), null for the rest
    // `delivered`: Steam's folder for it, already subscribed and on disk (a preset's base that came with it): imported as it is,
    // never acquired again (PresetDownloads.FetchAsync)
    public static async Task<LibraryItem> DownloadAsync(WallpaperDetail detail, string thumbnailUrl, string sourceId, CancellationToken ct, string? animatedUrl = null,
        bool oneOff = false, string? library = null, string? delivered = null)
    {
        var s = SettingsService.Load();
        var progress = new Progress<double>(v =>
            EventBus.Broadcast("download-progress", new Events.DownloadProgress(sourceId, v)));

        WallpaperDetail dl = detail;
        string? anim = animatedUrl;
        string? letGo = null; // a one-off's fetching subscription, unsubscribed once the library has its copy
        var route = WorkshopDownloader.Route.Direct; // how Steam's copy came (WorkshopDownloader.Took): a preset's base follows it
        try
        {
            if (detail.IsWorkshopAcquire && detail.WorkshopId != null)
            {
                // held for Steam's cooldown (WorkshopDownloader.CooldownHeld): how long is left too, so a page that missed the
                // steam-cooldown event counts down to the backend's end
                var ap = new Progress<(double, string)>(t => EventBus.Broadcast("download-progress", new Events.DownloadProgressWorkshop(sourceId, Math.Max(0, t.Item1), t.Item2,
                    t.Item2 == WorkshopDownloader.CooldownHeld ? (long)Math.Ceiling(SteamGate.CooldownRemaining.TotalMilliseconds) : null)));
                string dir;
                if (delivered != null) dir = delivered;
                else if (oneOff)
                {
                    var got = await WorkshopDownloader.AcquireOneOffAsync(detail.WorkshopId, s, ap, ct);
                    dir = got.Dir;
                    if (got.Subscribed) letGo = detail.WorkshopId;
                }
                else
                    // the Browse sidebar's toggle says "Subscribing…" meanwhile
                    using (WorkshopSubOps.Subscribing(detail.WorkshopId))
                    {
                        dir = await WorkshopDownloader.AcquireAsync(detail.WorkshopId, s, ap, ct, detail.Title);
                        route = WorkshopDownloader.Took(detail.WorkshopId);
                    }
                string url = dir;
                if (!detail.IsScene)
                {
                    var vf = await WorkshopDownloader.ResolveVideoFileAsync(dir);
                    if (!string.IsNullOrEmpty(vf)) url = vf;
                }
                // animated preview lives in the acquired workshop folder (preview.gif/webp)
                anim = ResolveLocalAnimatedPreview(dir) ?? anim;
                dl = new WallpaperDetail { Title = detail.Title, PreviewUrl = thumbnailUrl, DownloadUrl = url, IsScene = detail.IsScene, WorkshopId = detail.WorkshopId,
                    Resolution = detail.Resolution, AgeRating = detail.AgeRating, YoutubeUrl = detail.YoutubeUrl,
                    PageUrl = detail.PageUrl, AuthorName = detail.AuthorName, Description = detail.Description,
                    FileSizeBytes = detail.FileSizeBytes, Subscriptions = detail.Subscriptions,
                    Favorites = detail.Favorites, Tags = detail.Tags };
            }

            var item = await DownloadHelper.DownloadAsync(new DownloadHelper.Request(dl, sourceId)
            {
                ThumbnailUrl = thumbnailUrl, AnimatedUrl = anim, Library = library, CopyLocalFiles = s.CopyFilesInsteadOfSymlinking, OwnCopy = oneOff,
            }, detail.IsWorkshopAcquire ? null : progress, ct);
            if (item.WorkshopId is string wid && !oneOff) WorkshopUnsubQueue.Unblock(wid); // re-adding an item clears any pending unsubscribe
            SceneLoudnessOps.Imported(item, "download"); // a scene: its offline loudness estimate, in the background
            ScenePrewarmOps.Items([item], "download"); // …and its shader work, done before its first apply
            LibraryFactsOps.Kick("download"); // a web source's item: its frame size (a Workshop download saved Steam's tags)
            PreviewBackfill.Kick("download"); // its card's previews
            EventBus.Broadcast("download-progress", new Events.DownloadProgress(sourceId, 1.0, Done: true));
            // a preset brings its base scene, by this download's own mode and action (in the background, never throws)
            if (detail.IsWorkshopAcquire && item.IsScene && Presets.Read(item.VideoPath) != null) PresetDownloads.Start(item, () => PresetDownloads.FetchBaseAsync(item, oneOff, route));
            // …and one added from the Wallpaper Engine folder (Browse's "Wallpaper Engine (Local)") its base from beside it
            else if (!detail.IsWorkshopAcquire && detail.WorkshopId != null && item.IsScene && Directory.Exists(detail.DownloadUrl)
                && Presets.Read(item.VideoPath) != null)
                PresetDownloads.Start(item, () => PresetDownloads.AddLocalBaseAsync(item, detail.DownloadUrl, oneOff));
            return item;
        }
        finally { if (letGo != null) WorkshopDownloader.LetGoOfOneOff(letGo); }
    }

    // A volume keybind (`liascape volume up|down`, `/volume {delta}`): PlayerHelper.AdjustVolume moves the
    // global or the playing wallpaper's own volume (`VolumeKeyTarget`); the UI holds its own copies of both
    // and saves the settings whole — tell it which one changed, or its next save / open modal reverts it.
    public static void VolumeKey(int delta)
    {
        if (PlayerHelper.AdjustVolume(delta) is string item)
            BroadcastValues(item);
        else
            EventBus.Broadcast("settings-changed", new Events.SettingsChangedVolume(SettingsService.Load().Volume));
    }

    // The keybind actions, `liascape <action>` (the words of `liascape volume up` joined by `-`), run here or forwarded to a
    // running backend's `/action` (ActionForward); each one's whole work, by its name. An action returns what it has to
    // say (null = nothing). One that can't happen throws InvalidOperationException with why: next / previous / random or a
    // play when nothing in the library or the session can play (PlayerHelper.IsSkippedPath) — the same 409 as the
    // /next /prev /random routes.
    // scripts/liascape sends these names itself (its KEYBINDS): a new action goes there too. Guard: scripts/test-keybind-forward.sh
    private static readonly Dictionary<string, Func<string?>> ActionTable = new()
    {
        ["toggle-mute"] = () =>
        {
            if (PlayerHelper.IsUserMuted) PlayerHelper.SetUserMute(false);
            // an auto-mute, the player's or the backend's monitor's, lifts without becoming the user's own mute
            else if (PlayerHelper.IsMuted || PlayerHelper.AutoMutedInPlayer) PlayerHelper.UnmuteAuto();
            else PlayerHelper.SetUserMute(true);
            MuteChanged();
            return null;
        },
        ["toggle-pause"] = () =>
        {
            TogglePause();
            return null;
        },
        ["stop"] = StopAndSay,
        ["play"] = () => { PlayerHelper.Restore(); return null; },
        ["toggle-play"] = () =>
        {
            if (PlayerHelper.IsPlaying || LiascapePlayerProgram.IsActive) return StopAndSay();
            PlayerHelper.Restore();
            return null;
        },
        ["next"] = () => { PlayerHelper.NextWallpaper(); return null; },
        ["previous"] = () => { PlayerHelper.PreviousWallpaper(); return null; },
        ["random"] = () => { PlayerHelper.ApplyRandom(); return null; },
        ["volume-up"] = () => { VolumeKey(+5); return null; },
        ["volume-down"] = () => { VolumeKey(-5); return null; },
        ["toggle-loop-current"] = () => LoopCurrent(out var said) is string why ? throw new InvalidOperationException(why) : said,
        // the playlist bar, played as its Play button does; and the rotation ended with what plays kept (the tray's
        // "Play the playlist", on and off)
        ["play-playlist"] = () =>
        {
            var bar = PlaylistService.LoadCurrentState();
            if (bar == null || bar.VideoPaths.Count == 0) throw new InvalidOperationException("Playlist is empty");
            return PlayPlaylist(bar.VideoPaths, bar.Settings) is { Length: > 0 } why ? throw new InvalidOperationException(why) : null;
        },
        ["stop-playlist"] = () =>
        {
            if (!LiascapePlayerProgram.IsActive) throw new InvalidOperationException("no playlist is playing");
            EndPlaylist("all");
            return null;
        },
    };

    // `target`'s rotation ended, what it shows kept as a single wallpaper
    private static void EndPlaylist(string target)
    {
        if (target == "all")
        {
            var cur = LiascapePlayerProgram.CurrentPath ?? PlayerHelper.QueryCurrentPath();
            PlayerHelper.EndRotation();
            if (cur != null) SettingsService.Update(s => s.LastSession = new LastSession { Paths = [cur] });
            // every page re-reads what plays (/current.timed goes false)
            EventBus.Broadcast("wallpaper-changed", new Events.WallpaperChanged(cur));
            return;
        }
        var prog = PlayerProgram.For(target);
        var shown = prog.CurrentPath ?? LiascapePlayerMedia.ShownOn(target)?.FirstOrDefault();
        prog.End();
        if (shown != null)
            ScreensService.Update(f => { if (f.Screens.FirstOrDefault(s => s.Id == target) is { Follow: false } s) s.Session = new LastSession { Paths = [shown] }; });
        LiascapePlayerScreens.Announce();
    }

    // The in-app background and the tray's Pause / Resume follow at once (a switch's resume reaches them through /current): told
    // the value the player took, once it took it. The toggle waits in the queue, so a read right after asking still says the
    // old one. Guards: player-selftest PauseToggleAssertions, probe-matrix pause:appBg
    public static void TogglePause() =>
        PlayerHelper.TogglePause(paused => EventBus.Broadcast("pause-changed", new Events.PauseChanged(paused)));

    // the user's mute changed (toggle-mute, POST /mute): the tray's Mute follows. Guard: scripts/test-tray.sh § mute
    public static void MuteChanged() => EventBus.Broadcast("mute-changed", new Events.MuteChanged(PlayerHelper.IsMuted));

    // A saved playlist (the tray's Playlists): into the playlist bar, as Load playlist puts it, then played. null = it plays.
    // `from`: the item it plays from (the quick switcher's Enter on a saved playlist's card), else its own start.
    // `target`: "all" (All's bar, every screen) or a screen's id (its own bar and rotation, the others play on).
    public static string? PlayNamedPlaylist(string name, string? from = null, string target = "all")
    {
        // a name from a list read before a rename (the switcher's, the tray's menu) plays the playlist under its new one
        name = PlaylistService.Resolve(name) ?? name;
        if (!PlaylistService.ListNames().Contains(name) || LoadPlaylist(name) is not { } p) return $"no playlist named \"{name}\"";
        var saved = p.VideoPaths;
        p = WithoutTrashed(p); // a rotation would try the deleted ones too. Guard: scripts/test-item-actions.sh § the bar
        int at = from == null ? -1 : p.VideoPaths.IndexOf(from);
        if (from != null && at < 0) return $"\"{System.IO.Path.GetFileName(from.TrimEnd('/'))}\" isn't in the playlist \"{name}\" any more.";
        p.Name = name;
        if (PlayInBar(p, at, target) is { } why) return why;
        KeepPlaces(target, saved);
        return null;
    }

    // `p` into `target`'s playlist bar and played there, from item `at` (-1: its own start). null = it plays. The Play saves the bar
    // and the session, once nothing refuses it: a refused one leaves both, and a rotation that runs, as they are.
    // Guard: scripts/test-saved-playlists.sh § session kept; scripts/test-tray.sh § play-named; scripts/test-switcher.sh § pick "a refused
    // card leaves a running rotation alone"
    public static string? PlayInBar(CustomPlaylist p, int at, string target)
    {
        var why = at >= 0 ? PlayFrom(p.VideoPaths, at, p.Settings, target, name: p.Name ?? "")
            : PlayPlaylist(p.VideoPaths, p.Settings, target: target, name: p.Name ?? "");
        if (why.Length > 0) return why;
        EventBus.Broadcast("playlist-changed", new Events.PlaylistChanged(null, target));
        return null;
    }

    // ---- a saved playlist's delete and rename (the Load playlist dialog) ----
    // Delete: into the library's trash, one step on the Undo stack (the top bar's Undo, as a Library delete). Every playlist
    // bar saved as it (All's, each screen's own) becomes an unsaved playlist (no name: a restore and the rotation's resume key
    // follow it), its items and what plays untouched; every page re-reads the bar, the tray its menu. → the stored name, null
    // when none is saved under it. Its resume points leave the name with it, for a key only this delete's Undo knows: a new
    // playlist saved under the name starts from the top, and the Undo gives each screen its own back, as "<name> (2)" too.
    // Guard: scripts/test-saved-playlists.sh § delete, § bar, § screens, § moves; adapter IT § "screens: a saved playlist
    // renamed and deleted", § "a renamed playlist's resume point"; matrix plDelete
    public static string? DeletePlaylist(string name)
    {
        var dir = TrashedPlaylists.BatchDir(TrashedPlaylists.NewBatch());
        string stored, pointKey = TrashPoint(dir);
        List<string> bars;
        lock (_playlistOp)
        {
            using var _ = HoldPlaylistOp();
            var onBars = new Dictionary<string, List<string>>();
            foreach (var target in AllBars())
                if (PlaylistService.LoadState(target) is { } bar && PlaylistService.SameSaved(bar.Name, name)) onBars[target] = bar.VideoPaths ?? [];
            if (PlaylistService.Trash(name, dir, onBars) is not { } t) return null;
            stored = t.Name;
            LiascapePlayerProgram.MovePoint(LiascapePlayerProgram.KeyOf(stored), pointKey); // before the bars' keys change
            LibraryTrash.NamePlaces((_, at) => PlaylistService.SameSaved(at.Name, stored), pointKey); // no later playlist's of that name
            bars = NameBars(AllBars(), was => PlaylistService.SameSaved(was, stored), null);
            lock (_undoLock) { _undo.Add(new UndoBatch(dir, [], [], Playlist: new PlaylistUndo(stored, t.File, bars, pointKey))); _undoVersion++; }
        }
        BarsNamed(bars, stored, pointKey);
        EventBus.Broadcast("tray-changed", new { });
        return stored;
    }

    // The page's "Save playlist": `target` is the bar whose list it is, null when none said. An unnamed bar goes on as that playlist
    // (the page names it next), so the places the trash keeps on it do too; a bar that has a name already is saved as a copy, and
    // they stay the original's. Guard: scripts/test-trash-view.sh § renamed
    public static void SavePlaylist(string name, CustomPlaylist p, string? target)
    {
        lock (_playlistOp)
        {
            using var _ = HoldPlaylistOp();
            PlaylistService.Save(name, p);
            if (target != null && !string.IsNullOrWhiteSpace(name) && string.IsNullOrWhiteSpace(PlaylistService.LoadState(target)?.Name))
                LibraryTrash.NameUnnamed(target, p.VideoPaths, name);
        }
        EventBus.Broadcast("tray-changed", new { });
    }

    // Rename: refused when another playlist has the new name (both untouched); every playlist bar saved as it follows (its
    // name, so the tray, a restore and a running rotation's key name it, the rotation playing on), and so does where it left
    // off on each screen (MovePoint: whether it plays or not, first). Guard: scripts/test-saved-playlists.sh § rename, § bar,
    // § screens, § moves; adapter IT as above; matrix plRename
    public static PlaylistService.RenameOutcome RenamePlaylist(string name, string newName, out string stored)
    {
        List<string> bars;
        lock (_playlistOp)
        {
            using var _ = HoldPlaylistOp();
            var r = PlaylistService.Rename(name, newName, out var now);
            stored = now;
            if (r != PlaylistService.RenameOutcome.Renamed) return r;
            LiascapePlayerProgram.MovePoint(LiascapePlayerProgram.KeyOf(name), LiascapePlayerProgram.KeyOf(now)); // before the bars' keys change
            LibraryTrash.NamePlaces((_, at) => PlaylistService.SameSaved(at.Name, name), now);
            bars = NameBars(AllBars(), was => PlaylistService.SameSaved(was, name), now);
        }
        BarsNamed(bars, name, LiascapePlayerProgram.KeyOf(stored));
        EventBus.Broadcast("tray-changed", new { });
        return PlaylistService.RenameOutcome.Renamed;
    }

    // One saved playlist's delete, rename or Undo at a time, whole: its file, its resume points' move, the bars' names and the
    // places the trash keeps on it (LibraryTrash.NamePlaces: whoever reads or writes these holds this too, so that none is left
    // under a name that has moved on). Two
    // at once would log their moves in the wrong order, leave a bar on a name that is gone, or bring a playlist back before
    // its bars had left it. Taken first: `_playlistOp`, then `_undoLock`, then PlaylistService's own (`_bars`, `_edit`, each
    // with its file's lock inside) and PlaylistMoves'. Nothing under it waits for the player: MovePoint queues its send, and a
    // running rotation takes its key after it (BarsNamed). Guard: scripts/test-saved-playlists.sh § races
    private static readonly object _playlistOp = new();
    // and over every liascape process on this library, right inside it: a restore there of a playlist whose delete here still
    // runs would find its bars not yet left. Guard: scripts/test-saved-playlists.sh § trash
    private static IDisposable HoldPlaylistOp() => FileLock.Hold(Path.Combine(AppDirs.Data, "playlist-op"));

    // the key a deleted playlist's resume points wait under, by its folder in the trash: known after a restart too
    private static string TrashPoint(string batchDir) => "trash:" + Path.GetFileName(batchDir);

    // every playlist bar there may be: All's and each screen's own (one unplugged or back on All too: its bar is there for its
    // next play)
    private static IEnumerable<string> AllBars() => ScreensService.Load().Screens.Select(s => s.Id).Prepend("all");

    // these bars whose name passes `when` get the name `name` (null: unsaved), nothing else of them touched → the ones that did
    private static List<string> NameBars(IEnumerable<string> targets, Func<string?, bool> when, string? name) =>
        targets.Where(target => PlaylistService.NameState(target, when, name)).ToList();

    // a deleted playlist is back as `name`, on these bars too: the places the trash keeps on it are that name's again, and so are
    // the ones on the bars from while they had no name
    private static void PlacesBack(string pointKey, string name, List<string> bars)
    {
        LibraryTrash.NamePlaces((_, at) => at.Name == pointKey, name);
        foreach (var target in bars) LibraryTrash.NameUnnamed(target, PlaylistService.LoadState(target)?.VideoPaths, name);
    }

    // bars that had the name `was` got another (NameBars): their running rotations take the key, every page re-reads them.
    // `wasKey`: where that name's key went (MovePoint)
    private static void BarsNamed(List<string> bars, string? was, string? wasKey = null)
    {
        foreach (var target in bars)
        {
            if (PlaylistService.LoadState(target) is { } bar) ApplyBar(target, new CustomPlaylist { VideoPaths = bar.VideoPaths, Settings = bar.Settings, Name = was }, wasKey);
            SayBar(target, null);
        }
    }

    // A single wallpaper, as /apply plays it (the CLI's `liascape apply <path>`, the tray's Recent with the app closed): on
    // every screen, those with a wallpaper of their own too. null = it plays, else why not.
    // Guard: scripts/test-cross-process.sh § apply, the app closed
    public static string? ApplyOne(string path)
    {
        try { return ScreenOps.ApplyOn("all", path); }
        catch (InvalidOperationException e) { return e.Message; }
    }

    // GET /tray: what liascape-tray's menu shows (src/tray/), read again on every event it doesn't skip. Titles from the
    // library (a path the library doesn't hold shows its file name). `volume` is what the volume keys move now
    // (VolumeKeyTarget: the playing item's own, else the global).
    public static object TrayState()
    {
        var s = SettingsService.Load();
        var lib = LibraryService.LoadAll();
        var titles = new Dictionary<string, string>();
        foreach (var i in lib) if (!string.IsNullOrEmpty(i.VideoPath)) titles.TryAdd(i.VideoPath, i.Title);
        object Item(string p) => new { path = p, title = titles.TryGetValue(p, out var t) && !string.IsNullOrWhiteSpace(t) ? t : Path.GetFileNameWithoutExtension(p.TrimEnd('/')) };
        var cur = LiascapePlayerMedia.CurrentPathOrLast();
        var own = cur != null ? LibraryService.ReadVolumeOverride(cur) : null;
        int volume = cur != null && own is int o && s.VolumeKeyTarget != "global" ? o : s.Volume;
        bool active = LiascapePlayerProgram.IsActive;
        var bar = PlaylistService.LoadCurrentState();
        return new
        {
            showTrayIcon = s.ShowTrayIcon,
            playing = cur == null ? null : Item(cur),
            paused = cur != null && PlayerHelper.IsPausedNow(),
            muted = PlayerHelper.IsMuted,
            volume,
            playlist = new { active, name = string.IsNullOrEmpty(bar?.Name) ? null : bar!.Name, count = bar?.VideoPaths.Count ?? 0 },
            playlists = PlaylistService.ListNames(),
            recent = RecentWallpapers.Load().Where(p => p != cur && (titles.ContainsKey(p) || File.Exists(p) || Directory.Exists(p))).Take(8).Select(Item).ToList(),
        };
    }

    // every open page hears that nothing plays now
    private static string? StopAndSay()
    {
        PlayerHelper.Stop();
        EventBus.Broadcast("wallpaper-changed", new Events.WallpaperChanged(null));
        return null;
    }

    public static IReadOnlyCollection<string> Actions => ActionTable.Keys;

    public static string? RunAction(string action) => RunAction(action, out _);

    // null = done, else why it couldn't be done; `info` = what a done action has to say (the CLI prints it, the UI shows it)
    public static string? RunAction(string action, out string? info) => RunAction(action, null, null, out info);

    // `screen`: `--screen` (a name, connector, id, "focused" or "all"); null = the keybind reach (ScreenTarget.Resolve). Only
    // the playback commands take one. `session`: the press's, when another process took it (FocusedOutput). Guard:
    // adapter IT § "screens: --screen and the keybind reach", "screens: the focused screen"
    public static string? RunAction(string action, string? screen, FocusedOutput.Session? session, out string? info)
    {
        info = null;
        if (!ActionTable.TryGetValue(action, out var run)) return $"unknown action (one of: {string.Join(", ", Actions)})";
        try
        {
            if (!ScreenTarget.Commands.Contains(action))
            {
                if (screen != null) return ScreenTarget.OnlyThese(action);
                info = run();
                return null;
            }
            var (target, why) = ScreenTarget.Resolve(screen, session);
            if (why != null) return why;
            if (action == "toggle-loop-current")
            {
                if (target == "all" || ScreensService.Load().Screens.FirstOrDefault(s => s.Id == target) is { Follow: true }) { info = run(); return null; }
                return LoopCurrentOn(target!, out info);
            }
            // every screen of its own steps too on All (ScreenOps.Step)
            return ScreenOps.Step(target!, action == "previous" ? "prev" : action);
        }
        catch (InvalidOperationException e) { return e.Message; }
    }

    // toggle-loop-current on a screen of its own: its rotation (`prog:<id>`) stays on what it plays, or moves on again
    private static string? LoopCurrentOn(string id, out string? info)
    {
        info = null;
        var prog = PlayerProgram.For(id);
        var name = ScreensService.Load().Screens.FirstOrDefault(s => s.Id == id)?.Name ?? id;
        if (!prog.IsActive) return $"no playlist is rotating on {name} — its wallpaper already stays on screen";
        if (prog.ToggleKeep() is not bool keep) return "the player didn't answer — nothing changed";
        var path = prog.CurrentPath;
        string title = path == null ? "" : LibraryService.LoadAll().FirstOrDefault(i => i.VideoPath == path)?.Title ?? Path.GetFileNameWithoutExtension(path.TrimEnd('/'));
        info = keep ? $"Looping {title} on {name}. Its playlist stays on it until you toggle the loop again." : $"{name}'s playlist moves on again from {title}";
        EventBus.Broadcast("toggle-loop-current", new Events.ToggleLoopCurrent(keep, path, info, id));
        return null;
    }

    // `liascape toggle-loop-current` (a keybind to loop the current wallpaper indefinitely): toggles "keep
    // playing this one" — the rotation (the player's prog:main) stays on what plays, which loops, until toggled off; a
    // user switch still moves (and the keep holds that one), a Play of a playlist lifts it. The player keeps it across a
    // backend or player restart, and with the app closed the CLI toggles it straight on the player. A single wallpaper
    // (no rotation) already stays: said so, nothing changes. WS `toggle-loop-current {keep, path, message}` → the UI's status.
    public static string? LoopCurrent(out string? info)
    {
        info = null;
        var path = LiascapePlayerProgram.CurrentPath ?? PlayerHelper.QueryCurrentPath();
        string title = path == null ? "" : LibraryService.LoadAll().FirstOrDefault(i => i.VideoPath == path)?.Title ?? Path.GetFileNameWithoutExtension(path.TrimEnd('/'));
        if (!LiascapePlayerProgram.IsActive)
            return path == null ? "nothing is playing" : $"no playlist is rotating — {title} already stays on screen";
        if (LiascapePlayerProgram.ToggleKeep() is not bool keep) return "the player didn't answer — nothing changed";
        info = keep ? $"Looping {title}. The playlist stays on it until you toggle the loop again." : $"The playlist moves on again from {title}";
        EventBus.Broadcast("toggle-loop-current", new Events.ToggleLoopCurrent(keep, path, info));
        return null;
    }

    // The current playlist (the playlist bar) changed — `/playlist/state`, and a trash / undo that took items
    // out of it or put them back. Saved, then applied live to a running rotation.
    // `target`: All's bar or a screen's own (its program is `prog:<id>`)
    public static void SavePlaylistState(CustomPlaylist p, string target = "all") => EditPlaylistState(target, _ => p);

    // The same for a change made from what is saved (PlaylistService.UpdateState): no other save falls between its read and
    // its write. → whether anything was saved
    public static bool EditPlaylistState(string target, Func<CustomPlaylist?, CustomPlaylist?> change)
    {
        var (was, now) = PlaylistService.UpdateState(target, change);
        if (now != null) ApplyBar(target, was);
        return now != null;
    }

    // `target`'s bar changed: every open page showing it re-reads it, but for the one whose change it was (`client`: its
    // X-Liascape-Client), which reads it by itself
    private static void SayBar(string target, string? client) => EventBus.Broadcast("playlist-changed", new Events.PlaylistChanged(client, target));

    // What a trash took out of the library, until an Undo brings it back, and what "Clear library" deleted
    private static readonly System.Collections.Concurrent.ConcurrentDictionary<string, byte> _trashed = new(StringComparer.Ordinal);
    // …and what a trash still running has moved so far: off the bars, and in `_trashed`, once all of it is done
    private static readonly System.Collections.Concurrent.ConcurrentDictionary<string, byte> _leaving = new(StringComparer.Ordinal);

    // A list somebody else made (a page's bar, a Play's, a saved playlist's) without the items trashed since: it would put them
    // back as empty tiles. One whose files are there again (imported anew) stays. Guard: scripts/test-item-actions.sh § bars
    // told, § the bar
    private static CustomPlaylist WithoutTrashed(CustomPlaylist p) => p.VideoPaths?.Any(Gone) != true ? p
        : new CustomPlaylist { VideoPaths = p.VideoPaths.Where(x => !Gone(x)).ToList(), Settings = p.Settings, Name = p.Name };
    private static bool Gone(string x) => _trashed.ContainsKey(x) && !File.Exists(x) && !Directory.Exists(x);

    // A saved playlist as it loads: without the wallpapers deleted before this backend started, which `_trashed` no longer
    // knows (LibraryStore.Removed). One it does know stays in: the bar's save leaves it out and notes its place for its Undo
    // (KeepPlaces). The playlist's file is as it was. Guard: scripts/test-item-actions.sh § the bar, after a restart
    public static CustomPlaylist? LoadPlaylist(string name)
    {
        if (PlaylistService.Load(name) is not { } p) return null;
        var gone = LibraryStore.Removed((p.VideoPaths ?? []).Where(x => !_trashed.ContainsKey(x)));
        return gone.Count == 0 ? p
            : new CustomPlaylist { VideoPaths = p.VideoPaths!.Where(x => !gone.Contains(x)).ToList(), Settings = p.Settings, Name = p.Name };
    }

    // `target`'s bar saved from such a list. `Whole` false: trashed items were left out, so the sender's list isn't the bar's
    private static (CustomPlaylist? Was, CustomPlaylist? Now, bool Whole) SaveSent(string target, Func<CustomPlaylist?, CustomPlaylist> make)
    {
        List<string> sent = [];
        var (was, now) = PlaylistService.UpdateState(target, bar =>
        {
            var p = make(bar);
            sent = p.VideoPaths ?? [];
            return WithoutTrashed(p);
        });
        bool whole = (now?.VideoPaths?.Count ?? 0) == sent.Count;
        if (!whole) KeepPlaces(target, sent);
        return (was, now, whole);
    }

    // The page's save of its bar (POST /playlist/state) → whether all it sent is on it
    public static bool SaveSentState(string target, Func<CustomPlaylist?, CustomPlaylist> make)
    {
        var (was, _, whole) = SaveSent(target, make);
        ApplyBar(target, was);
        return whole;
    }

    // Where a list just saved to `target`'s bar had its trashed items: their Undo puts them there, the playlist loaded since the
    // delete included. An index counts without the items an older step holds, which are still in the trash when this one's come
    // back. Never called with a bar's lock held (the lock order: `_playlistOp`). Guard: scripts/test-item-actions.sh § the bar
    private static void KeepPlaces(string target, List<string> sent)
    {
        if (!sent.Any(Gone)) return;
        lock (_playlistOp)
        {
            using var _ = HoldPlaylistOp();
            lock (_undoLock) KeepPlacesNow(target, sent);
        }
    }

    private static void KeepPlacesNow(string target, List<string> sent)
    {
        var gone = sent.Select((p, i) => (Path: p, Index: i, Step: Gone(p) ? _undo.FindLastIndex(b => b.Items.Any(x => x.VideoPath == p)) : -1))
            .Where(x => x.Step >= 0).ToList();
        foreach (var (path, index, step) in gone)
        {
            var b = _undo[step];
            List<(string Path, int Index)>? places = b.FromPlaylist;
            if (target != "all" && b.FromScreens is { } own && !own.TryGetValue(target, out places)) own[target] = places = [];
            places!.RemoveAll(x => x.Path == path);
            places.Add((path, index - gone.Count(x => x.Index < index && x.Step < step)));
        }
        // for a restore from the list too: with the places the bar had while it is the same one, in their stead when it isn't
        if (PlaylistService.LoadState(target) is not { } now) return;
        foreach (var step in gone.GroupBy(x => x.Step, x => x.Path))
        {
            var saved = LibraryTrash.LoadPlaces(_undo[step.Key].BatchDir);
            var at = new LibraryTrash.BarPlaces(now.Name, step.Distinct().ToList(), now.VideoPaths, sent.Distinct().ToList());
            if (saved.TryGetValue(target, out var old) && old.Same(now))
                at = at with { Items = at.Items.Union(old.Items).ToList(), Order = LibraryTrash.Into(at.Order, old.Order, _ => true) };
            saved[target] = at;
            LibraryTrash.SavePlaces(_undo[step.Key].BatchDir, saved);
        }
    }

    private static readonly object _applying = new();

    // A saved bar to its running rotation, from what it held before. What it holds now is read here, one bar at a time: of two
    // saves at once, the last one to be applied carries the newest, whichever that is.
    private static void ApplyBar(string target, CustomPlaylist? was, string? wasKey = null)
    {
        var prog = PlayerProgram.For(target);
        bool takes = prog.TakesEdits; // may ask the player, so outside the lock: what is under it only queues
        lock (_applying)
            if (PlaylistService.LoadState(target) is { } now)
            {
                if (was != null) prog.BarEdited(was, now, wasKey); // nobody to take it now, or it doesn't arrive: kept for its return
                if (takes) ApplyToProgram(prog, was, now);
                SessionFollows(target);
            }
    }

    // A last session that is a playlist is this bar's: a restore replays it on the bar's order and settings and under its name, so
    // an item taken out or deleted must not come back with it, nor one added be missing. An emptied bar leaves it, as it does the
    // rotation. Guard: scripts/test-saved-playlists.sh § session
    // The bar is read as the session is written, under the session's lock: a Play saves its bar first and then its session, so
    // this sees the Play's bar or is written over by it. Guard: the same script's § session kept
    private static void SessionFollows(string target)
    {
        HoldForTest();
        List<string> paths = [];
        bool Stale(LastSession? s) => s is { Playlist: true } && (paths = PlaylistService.LoadState(target)?.VideoPaths ?? []).Count > 0
            && !s.Paths.SequenceEqual(paths);
        if (target == "all")
        {
            if (Stale(SettingsService.Load().LastSession))
                SettingsService.Update(s => { if (Stale(s.LastSession)) s.LastSession = new LastSession { Paths = paths, Playlist = true }; });
        }
        else if (ScreensService.Load().Screens.Any(s => s.Id == target && Stale(s.Session)))
            ScreensService.Update(f => { if (f.Screens.FirstOrDefault(s => s.Id == target) is { } s && Stale(s.Session)) s.Session = new LastSession { Paths = paths, Playlist = true }; });
    }

    // tests only: while the file `LIASCAPE_TEST_SESSION_HOLD` names exists (20 s at most), an edit waits here, its bar saved and
    // its session not, with `<file>.in` there as long as it does: a Play can come between the two on purpose
    private static void HoldForTest()
    {
        if (Environment.GetEnvironmentVariable("LIASCAPE_TEST_SESSION_HOLD") is not { Length: > 0 } hold || !File.Exists(hold)) return;
        File.WriteAllText(hold + ".in", "");
        for (int i = 0; i < 1000 && File.Exists(hold); i++) Thread.Sleep(20);
        File.Delete(hold + ".in");
    }

    // A settings save to every running rotation, All's and each screen's own: what it changes for each, by that one's own bar.
    // The globals are read again under the lock, as a bar is above. Guard: adapter IT § "screens: the global playlist
    // settings reach every rotation that follows them"
    public static void ApplySettingsToRotations(AppSettings was, AppSettings now)
    {
        // a bar on the globals takes all of them: nothing changed there, nothing changed for any (and the player isn't asked)
        if (!PlayerProgram.ChangeOf(was, null, now, null).Any) return;
        foreach (var prog in PlayerProgram.Known)
        {
            if (!prog.TakesEdits) continue; // outside the lock, as above
            lock (_applying)
            {
                var bar = PlaylistService.LoadState(prog.Target)?.Settings;
                prog.ApplyChange(was, bar, SettingsService.Load(), bar);
                // a bar given its own values as this was saved: to that save the globals were these already, to this one the
                // bar had its own already, so with the same value in both neither sees a change
                if (bar?.OverrideGlobalSettings == true) prog.ReconcileSettings();
            }
        }
    }

    // The playlist bar's save → the player's program, live, diffed prev → now (an unrelated save sends nothing): the
    // items (+ the bar's identity: another playlist loaded into the bar or "Save as" → its key, sent first so the player
    // keeps the old one's resume point, PlayerProgram.SetKey), the order, the effective limits / rotation / transition / start mode.
    private static void ApplyToProgram(PlayerProgram prog, CustomPlaylist? prevP, CustomPlaylist p)
    {
        bool orderChanged = (prevP?.Settings.Order ?? PlaylistOrder.Sequential) != p.Settings.Order;
        bool listChanged = prevP == null || !prevP.VideoPaths.SequenceEqual(p.VideoPaths);
        string key = LiascapePlayerProgram.KeyOf(p.Name, prog.Target);
        bool keyChanged = LiascapePlayerProgram.KeyOf(prevP?.Name, prog.Target) != key;
        if ((listChanged || keyChanged) && p.VideoPaths.Count > 0) prog.SetItems(p.VideoPaths, key);
        if (orderChanged) prog.SetOrder(p.Settings.Order == PlaylistOrder.Shuffle);
        var g = SettingsService.Load();
        prog.ApplyChange(g, prevP?.Settings, g, p.Settings);
    }

    // Delete from source — enqueue the (durable) unsubscribe + soft-delete the entries; the unsubscribe reaches Steam after its
    // Undo window (SteamOps.DrainAfterUndoWindow).
    // `failed` (when given) collects the items that stayed in the library (see Trash); their unsubscribe leaves the queue
    // again, so Steam never loses a subscription whose item is still here. `client`: as Trash's.
    public static string DeleteFromSource(List<LibraryItem> items, List<LibraryItem>? failed = null, string? client = null)
    {
        var ids = items.Where(i => i.WorkshopId != null).Select(i => i.WorkshopId!).Distinct().ToList();
        foreach (var i in items) if (i.WorkshopId != null) SteamTodo.RememberTitle(i.WorkshopId, i.Title); // its Steam to-do entry's name
        // queued (and kept out of auto-import) before the trash starts, held while it runs (`active`): no drain another request
        // starts meanwhile, an explicit one included, finds them due, so an item that stays can still be taken back out
        // untouched. Its Undo window is set once the trash is done (DrainAfterUndoWindow), before the trash's hold ends.
        // Guard: scripts/test-steam-signin.sh § 2 (presets) "…its subscription is kept"
        var all = ids.ToList();
        WorkshopUnsubQueue.AddPending(ids, active: true);
        failed ??= [];
        bool ended = false;
        try { var batch = Trash(items, failed: failed, client: client); ended = true; return batch; }
        finally
        {
            // cut short (settings.json can't be written): every item still in the library keeps its subscription, or Steam would
            // delete the files its link leads to. Guard: scripts/test-steam-signin.sh § 2 "a Delete from source that fails as a whole"
            if (!ended) failed.AddRange(items.Except(failed).Where(StillHere).ToList());
            var stay = failed.Where(i => i.WorkshopId != null).Select(i => i.WorkshopId!).ToList();
            if (stay.Count > 0) { WorkshopUnsubQueue.Withdraw(stay); ids = ids.Except(stay).ToList(); }
            if (ids.Count > 0) SteamOps.DrainAfterUndoWindow(ids);
            WorkshopUnsubQueue.EndActive(all);
        }
    }

    // (one whose entry can't be read counts as here)
    private static bool StillHere(LibraryItem i) { try { return LibraryStore.GetMeta(i.VideoPath) != null; } catch { return true; } }

    // Soft-delete to trash. The items leave the playlist too (an undo puts them back where they were) —
    // live, so a running rotation never plays a trashed file — and when one was on screen (or about to
    // be: the incoming side of a switch), playback advances to the next survivor or stops.
    // `undoable` false: a removal the user didn't make (a watched folder's link whose file is gone, Web/FolderWatch.cs): the
    // items are deleted (LibraryService.Delete / DeleteLink: a link is unlinked, its target never touched) with no Undo to offer.
    // `failed` (when given) collects the items that couldn't be removed: an item's saved entry in the trash couldn't be written
    // or its folder couldn't be moved there (LibraryService.Trash), so it stays in the library with its files and the route's
    // answer names it.
    // `sourceGone`: the watch's own removal, of links alone (LibraryService.DeleteLink); every other one is the user's,
    // whose files no watched folder brings in again.
    // Guard: scripts/test-folder-import.sh § watch "every way out"
    // `client`: the page that asked (its X-Liascape-Client), null for none: every other page hears `playlist-changed` for each
    // bar that lost an item. Guards: scripts/test-item-actions.sh § bars told, probe-hidden bar:elsewhere
    public static string Trash(List<LibraryItem> items, bool undoable = true, List<LibraryItem>? failed = null, string? client = null,
        bool sourceGone = false)
    {
        if (items.Count == 0) return "";
        string batchDir = Path.Combine(LibraryService.TrashPath, Guid.NewGuid().ToString("N")[..8]);
        lock (_filling) _filling.Add(batchDir);
        try
        {
            var forgotten = sourceGone ? [] : FolderImportOps.Forget(items);
            try { return TrashInto(batchDir, items, undoable, sourceGone, failed, client); }
            finally
            {
                // the delete is done by now: one that stayed is only left out of its watched folder's passes
                try { FolderImportOps.Remember(forgotten); }
                catch (Exception e) { Console.Error.WriteLine($"watched folders: what a delete left in the library isn't theirs again ({e.Message})"); }
            }
        }
        // whatever failed, or every restore of this batch would wait for good. Guard: scripts/test-trash-view.sh § meanwhile
        finally { lock (_filling) { _filling.Remove(batchDir); Monitor.PulseAll(_filling); } }
    }

    // The batches a delete is still filling. A restore from the list waits for the delete's end: the wallpaper is off the bars and
    // in an Undo step only then, and a restore before that would be undone by both. Guard: scripts/test-trash-view.sh § meanwhile
    private static readonly HashSet<string> _filling = new(StringComparer.Ordinal);
    private static void WaitFilled(string batchDir) { lock (_filling) while (_filling.Contains(batchDir)) Monitor.Wait(_filling); }

    private static string TrashInto(string batchDir, List<LibraryItem> items, bool undoable, bool linksOnly, List<LibraryItem>? failed, string? client)
    {
        List<LibraryItem> done = [], inBatch = []; // what left the library, and what of it this trash holds for its Undo
        var shown = ShownOrIncoming();
        // what each screen of its own shows: it moves on by itself, and All's advance below is only for what All shows
        var ownShown = LiascapePlayerScreens.OwnTargets().ToDictionary(id => id, id => LiascapePlayerMedia.ShownOn(id) ?? []);
        if (ownShown.Count > 0)
        {
            var all = LiascapePlayerScreens.ConnectorsOf("all").Count > 0 ? LiascapePlayerMedia.ShownOn("all") ?? [] : [];
            shown = shown.Where(p => all.Contains(p) || !ownShown.Values.Any(o => o.Contains(p))).ToList();
        }
        var pl = PlaylistService.LoadCurrentState();
        var ownBars = ScreensService.Load().Screens.ToDictionary(sc => sc.Id, sc => PlaylistService.LoadState(sc.Id));

        foreach (var item in items)
        {
            try
            {
                if (linksOnly) { if (LibraryService.DeleteLink(item)) done.Add(item); else failed?.Add(item); }
                else if (!undoable) { LibraryService.Delete(item); done.Add(item); }
                else if (LibraryService.Trash(item, batchDir, () => _leaving[item.VideoPath] = 0)) { done.Add(item); inBatch.Add(item); }
                // Another delete has it (this one was asked while that one ran, or by a page still showing it): its step is the
                // Undo, with its places on the bars, which that one takes it off. A step here would come first and bring back
                // nothing. One no delete here knows leaves the bars, with no step. Guard: scripts/test-item-actions.sh § the bar
                else if (!_trashed.ContainsKey(item.VideoPath) && !_leaving.ContainsKey(item.VideoPath)) done.Add(item);
            }
            catch { failed?.Add(item); }
        }
        // one another process has restored already is in the library: it leaves no bar and has no Undo
        foreach (var i in inBatch.Where(i => !LibraryTrash.Holds(batchDir, i.VideoPath)).ToList())
        {
            inBatch.Remove(i); done.Remove(i); _leaving.TryRemove(i.VideoPath, out _);
        }
        if (done.Count == 0) return batchDir;
        // their preview clips live as long as they are in the library (an undo makes them again)
        foreach (var i in done) if (LibraryStore.Locate(i.VideoPath) is { } l) ClipStore.ForgetUnder(LibraryStore.ItemDir(l));
        var del = new HashSet<string>(done.Select(i => i.VideoPath));
        foreach (var p in del) { _trashed[p] = 0; _leaving.TryRemove(p, out _); } // before the bars: a save from here on has them no more (WithoutTrashed)
        // For the Undo: where they were on a bar when the delete began (the page that deletes may have saved its bar without them
        // since), and any added since
        List<(string Path, int Index)> Places(CustomPlaylist? began, List<(string Path, int Index)> gone)
        {
            var at = began?.VideoPaths.Select((p, i) => (Path: p, Index: i)).Where(x => del.Contains(x.Path)).ToList() ?? [];
            at.AddRange(gone.Where(g => !at.Any(r => r.Path == g.Path)).ToList());
            return at;
        }
        // …and for a restore from the trash's list: as it was then, under the name its playlist has now
        static CustomPlaylist? Began(CustomPlaylist? bar) =>
            bar == null ? null : new CustomPlaylist { VideoPaths = bar.VideoPaths, Settings = bar.Settings, Name = PlaylistService.NameNow(bar.Name) };
        CustomPlaylist? barWas;
        List<(string Path, int Index)> barGone;
        var fromScreens = new Dictionary<string, List<(string Path, int Index)>>(StringComparer.Ordinal);
        var screensWere = new List<(string Id, CustomPlaylist? Was)>(); // the screens whose bar this took something off
        // no rename between the bars' names being read and their places written (NamePlaces)
        lock (_playlistOp)
        {
            using var _ = HoldPlaylistOp();
            // off the bar as it is now, an edit saved since the trash began kept; a running rotation follows below
            (barWas, barGone) = TakeOut("all", del);
            var removed = Places(pl, barGone);
            // each screen's own bar loses them too, shown there or not (a rotation would play a trashed file); the Undo puts
            // them back where they were. Guard: adapter IT § "screens: a playlist per screen"
            var places = new Dictionary<string, LibraryTrash.BarPlaces>();
            if (undoable && PlacesOn("all", barWas, Began(pl), del, batchDir) is { } onAll) places["all"] = onAll;
            foreach (var sc in ScreensService.Load().Screens)
            {
                var (was, gone) = TakeOut(sc.Id, del);
                if (Places(ownBars.GetValueOrDefault(sc.Id), gone) is { Count: > 0 } at) fromScreens[sc.Id] = at;
                if (undoable && PlacesOn(sc.Id, was, Began(ownBars.GetValueOrDefault(sc.Id)), del, batchDir) is { } onOwn) places[sc.Id] = onOwn;
                if (gone.Count > 0) screensWere.Add((sc.Id, was));
            }
            if (inBatch.Count > 0) lock (_undoLock)
            {
                _undo.Add(new UndoBatch(batchDir, inBatch, removed, FromScreens: fromScreens)); _undoVersion++;
                // a step that waited for a name one of these held comes before them: undone first, they would take it back, and the
                // item the user asked for could never return. Guard: scripts/test-item-actions.sh § undo fails
                var names = done.Select(i => LibraryStore.Locate(i.VideoPath)).ToHashSet();
                var waited = _undo.Where(b => b.Tried && b.Items.Any(i => LibraryStore.Locate(i.VideoPath) is { } l && names.Contains(l))).ToList();
                _undo.RemoveAll(waited.Contains);
                _undo.AddRange(waited);
                if (places.Count > 0) LibraryTrash.SavePlaces(batchDir, places);
            }
        }
        foreach (var (id, was) in screensWere) ApplyBar(id, was);

        // a trashed base scene's presets can't play now: off screen like a trashed item, skipped by the rotation, but
        // they stay in the library and the playlist (Undo, or the base downloaded again, makes them playable)
        var off = PresetsOf(done).Where(p => !del.Contains(p) && PlayerHelper.PresetUnplayableReason(p) != null).ToHashSet();
        if (off.Count > 0) LiascapePlayerProgram.PushItems();
        var playing = shown.FirstOrDefault(p => del.Contains(p) || off.Contains(p));
        foreach (var (id, onIt) in ownShown)
            if (onIt.Any(p => del.Contains(p) || off.Contains(p))) AdvanceScreenAfterDelete(id, del, off);
        if (playing != null) StopOrAdvanceAfterDelete(playing, del, pl, off);
        else if (barGone.Count > 0) ApplyBar("all", barWas);
        // the bars before the library: a tile leaves while the page still has its picture
        if (barGone.Count > 0) SayBar("all", client);
        foreach (var (id, _) in screensWere) SayBar(id, client);
        // every open page re-reads the library (the Library drops the cards, the live background a removed video, a base's
        // presets grey out), the one that trashed too: its own read comes back equal (`keepSame`), so nothing flickers.
        // Guard: probe-settings bg:removedOutside
        EventBus.Broadcast("library-synced", new Events.LibrarySynced(0));
        return batchDir;
    }

    // Settings' "Clear library": every wallpaper in it deleted for good, no Undo (what was trashed before keeps its own). As
    // after a delete they leave All's bar and each screen's own, no later save puts them back (`_trashed`) and every page is
    // told, the one that asked too: its own read is only the library. What is on screen plays on, as a single wallpaper once
    // its rotation has nothing left; a rotation with items of its own goes on with those.
    // Guards: scripts/test-item-actions.sh § clear library, adapter IT § "Clear library"
    public static void ClearLibrary()
    {
        var targets = AllBars().ToList();
        var had = LibraryService.LoadAll();
        var known = had.Select(i => i.VideoPath).ToList();
        var forgotten = FolderImportOps.Forget(had);
        // the pictures picked for its scenes go too; a source that is only linked here keeps its index, where it is
        var picked = LibraryStore.Sources.Where(s => !LibraryService.IsSymlink(LibraryStore.SourceDir(s)))
            .ToDictionary(s => s, s => LibraryStore.LoadIndex(s).Values.SelectMany(m => SceneFiles.Named(m)).ToList());
        var cleared = LibraryService.DeleteAll(); // a source that is away (a drive) loses nothing
        SceneFiles.Release(picked.Where(p => cleared.Contains(p.Key)).SelectMany(p => p.Value));
        FolderImportOps.Remember(forgotten);
        ClipStore.ForgetUnder(LibraryStore.Root);
        // …and what the bars and rotations name that the library didn't list (a link whose target is away). What couldn't be
        // deleted is in the library still, and stays.
        known.AddRange(targets.SelectMany(t => (PlaylistService.LoadState(t)?.VideoPaths ?? []).Concat(PlayerProgram.For(t).Paths ?? [])));
        var del = known.Where(p => LibraryStore.Locate(p) is { } l && cleared.Contains(l.Source)
            && !File.Exists(p) && !Directory.Exists(p) && !LibraryService.IsSymlink(LibraryStore.ItemDir(l))).ToHashSet();
        foreach (var p in del) _trashed[p] = 0; // before the bars, as in Trash
        var told = new List<string>();
        foreach (var target in targets)
        {
            var (was, gone) = TakeOut(target, del);
            if (gone.Count > 0) told.Add(target);
            var prog = PlayerProgram.For(target);
            if (!prog.IsActive)
            {
                if (gone.Count > 0) ApplyBar(target, was); // for a player that is restarting
                continue;
            }
            bool barLeft = PlaylistService.LoadState(target)?.VideoPaths is { Count: > 0 };
            if (gone.Count > 0 && barLeft) { ApplyBar(target, was); continue; }
            // the bar has nothing for it: its own items (an emptied bar's rotation plays on). An empty list is never sent to
            // the player, so a rotation with none left is ended.
            var items = prog.Paths;
            var left = items?.Where(p => !del.Contains(p)).ToList();
            if (left == null ? !barLeft : left.Count == 0) EndPlaylist(target);
            else if (left != null && left.Count < items!.Count) prog.SetItems(left);
        }
        foreach (var target in told) SayBar(target, null);
        EventBus.Broadcast("library-synced", new Events.LibrarySynced(0));
    }

    // A trash's items out of `target`'s saved bar, the rest of it as it is saved now → the bar before, and what left it, where
    // it was. A running rotation isn't told: ApplyBar. Guard: scripts/test-saved-playlists.sh § races "a wallpaper's delete"
    private static (CustomPlaylist? Was, List<(string Path, int Index)> Gone) TakeOut(string target, HashSet<string> del)
    {
        List<(string Path, int Index)> gone = [];
        var (was, _) = PlaylistService.UpdateState(target, bar =>
        {
            if (bar == null) return null;
            gone = bar.VideoPaths.Select((p, i) => (Path: p, Index: i)).Where(x => del.Contains(x.Path)).ToList();
            return gone.Count == 0 ? null
                : new CustomPlaylist { VideoPaths = bar.VideoPaths.Where(p => !del.Contains(p)).ToList(), Settings = bar.Settings, Name = bar.Name };
        });
        return (was, gone);
    }

    // The library's presets of these items when they are base scenes (by Workshop id: Presets.PresetPathsOf).
    // Guard: adapter IT § presets "the base trashed", scripts/test-presets.sh § 3
    private static List<string> PresetsOf(IEnumerable<LibraryItem> items)
    {
        var paths = new List<string>();
        foreach (var i in items)
        {
            if (!PlayerHelper.IsScenePath(i.VideoPath) || i.IsPreset) continue;
            var id = i.WorkshopId ?? (LibraryStore.Locate(i.VideoPath) is { Source: LibraryStore.Local or LibraryStore.Workshop } l ? l.Key : null);
            if (id != null) paths.AddRange(Presets.PresetPathsOf(id));
        }
        return paths.Distinct().ToList();
    }

    // A trashed item on a screen of its own: its own playlist, which has lost it already (Trash), moves on, a
    // single wallpaper steps to the library's next; nothing left to play there → it follows All again.
    private static void AdvanceScreenAfterDelete(string id, HashSet<string> del, IReadOnlySet<string> off)
    {
        var prog = PlayerProgram.For(id);
        try
        {
            if (prog.IsActive)
            {
                var bar = PlaylistService.LoadState(id);
                var keep = (bar?.VideoPaths ?? prog.Paths?.ToList() ?? []).Where(x => !del.Contains(x)).ToList();
                // a survivor that can play on this screen (a scene where it has scenes off can't): else it follows All
                bool scenesOk = PlayerHelper.ScenesPlayableOn(id, SettingsService.Load());
                if (keep.Any(x => !off.Contains(x) && !PlayerHelper.IsSkippedPath(x, scenesOk)))
                {
                    if (bar == null) prog.SetItems(keep);
                    prog.Next();
                    return;
                }
            }
            else
            {
                PlayerHelper.StepScreen(id, "next");
                return;
            }
        }
        catch (InvalidOperationException) { } // nothing in the library can play
        ScreenOps.Patch(id, System.Text.Json.JsonSerializer.SerializeToElement(new { follow = true }));
    }

    // what's on screen or about to be (either output, the incoming side of a switch), or parked while no output shows it
    private static List<string> ShownOrIncoming() => LiascapePlayerMedia.ShownOrIncomingPaths();

    // `playing` (trashed, or a preset of a trashed base: `off`) was on screen. A playlist session plays on from the next
    // surviving item after it (wrapping), like the old app; a single item / no playable survivor stops. `off` stays in
    // the playlist (its `skip` flag passes it by). `pl`: the bar as it was before the trash; it is saved without the items
    // already, with any edit made since.
    private static void StopOrAdvanceAfterDelete(string playing, HashSet<string> del, CustomPlaylist? pl, IReadOnlySet<string> off)
    {
        if (LiascapePlayerProgram.IsActive)
        {
            // .claude/rules/backend/api.md § Session and playlist operations: the program's items lose it (the bar's survivors), then the rotation goes
            // on to the next survivor at once — the item after the trashed one's place (the reorder rule)
            var keep = (PlaylistService.LoadCurrentState()?.VideoPaths ?? LiascapePlayerProgram.Paths?.ToList() ?? []).Where(x => !del.Contains(x)).ToList();
            // one that can play on All (a scene while scenes are off or a follower has them off, a crashed one can't): else it
            // stops, for a Next with nothing to go to leaves the trashed one on screen.
            // Guard: adapter IT § "trash of the playing wallpaper with nothing playable left in the playlist"
            bool scenesOk = PlayerHelper.ScenesPlayableOn("all", SettingsService.Load());
            if (keep.Any(x => !off.Contains(x) && !PlayerHelper.IsSkippedPath(x, scenesOk)))
            {
                if (pl != null) ApplyBar("all", pl);
                else LiascapePlayerProgram.SetItems(keep);
                LiascapePlayerMedia.QueueNewSession(); // I1, as a play-from of the survivors: it plays on
                LiascapePlayerProgram.Next();
                return;
            }
            if (pl != null) ApplyBar("all", pl);
            PlayerHelper.Stop();
            EventBus.Broadcast("wallpaper-changed", new Events.WallpaperChanged(null));
            return;
        }
        var s = SettingsService.Load();
        var sess = s.LastSession;
        var playlistBar = pl?.VideoPaths ?? [];
        var bar = PlaylistService.LoadCurrentState();
        var survivors = (bar?.VideoPaths ?? []).Where(p => !del.Contains(p)).ToList();
        if (sess is { Playlist: true })
        {
            // the bar's settings as they are (order, rotation, transitions): a fresh PlaylistSettings would drop them
            var ps = bar?.Settings?.Clone() ?? new PlaylistSettings();
            int at = playlistBar.IndexOf(playing);
            if (at >= 0 && survivors.Count > 0)
            {
                // the next survivor that can play: a preset that can't is refused by PlayFrom, which would leave the trashed
                // item on screen; none left → stop
                var next = Enumerable.Range(1, playlistBar.Count).Select(k => playlistBar[(at + k) % playlistBar.Count])
                    .FirstOrDefault(p => survivors.Contains(p) && PlayerHelper.PresetUnplayableReason(p) == null);
                // saves the playlist bar's survivors as the playlist; refused (none of them can play) → stopped below
                if (next != null && PlayFrom(survivors, survivors.IndexOf(next), ps) == "") return;
            }
            else
            {
                // the session plays something the playlist bar doesn't hold — play on from its own survivors
                var rest = sess.Paths.Where(p => !del.Contains(p)).ToList();
                if (rest.Count > 0 && PlayPlaylist(rest, ps, persistPaths: pl != null ? survivors : null) == "") return;
            }
        }
        PlayerHelper.Stop();
        EventBus.Broadcast("wallpaper-changed", new Events.WallpaperChanged(null));
    }

    // Kind: "trash" (items back in the library), "hide" (cards shown again), "screens" (a wallpaper set per screen again) or "playlist" (a saved playlist back, `Title` its name). Count, Title and Paths: what came back; Failed:
    // the items still in the trash, which another Undo tries again (`NameTaken`: another item has their name in the library, so
    // it can only work once that one is gone). Ok false: nothing came back.
    public record UndoResult(bool Ok, int Count, string? Title, string? Message = null, string Kind = "trash", IReadOnlyList<string>? Paths = null, List<(LibraryItem Item, bool NameTaken)>? Failed = null);

    // A Hide the user made: the keys it newly hides (as the write found the file: another process may have hidden one
    // meanwhile) go on the Undo stack as one step (none new: nothing to undo). → the new state
    public static HiddenItems.State Hide(string scope, IReadOnlyDictionary<string, HiddenItems.Entry> entries)
    {
        lock (_undoLock)
        {
            var s = HiddenItems.Change(scope, entries, [], out var added);
            var fresh = added.Select(k => (k, entries[k].Title)).ToList();
            if (fresh.Count > 0) { _undo.Add(new UndoBatch("", [], [], new HideUndo(scope, fresh))); _undoVersion++; }
            EventBus.Broadcast("hidden-changed", s);
            return s;
        }
    }

    // the Hidden filter row's Unhide (not on the Undo stack: Hide is its way back)
    public static HiddenItems.State Unhide(string scope, IEnumerable<string> keys)
    {
        var s = HiddenItems.Change(scope, new Dictionary<string, HiddenItems.Entry>(), keys);
        EventBus.Broadcast("hidden-changed", s);
        return s;
    }

    // "Start over" with a damaged hidden.json (HiddenItems.StartOver). Every Hide still on the Undo stack leaves it: what they
    // hid shows already, so an Undo would seem to do nothing. Every page gets the state, set aside just now or not (a page that
    // still says that the list can't be read shows its cards).
    public static HiddenItems.State StartHiddenOver(out string? aside)
    {
        lock (_undoLock)
        {
            var s = HiddenItems.StartOver(out aside);
            if (aside != null && _undo.RemoveAll(b => b.Hidden != null) > 0) _undoVersion++;
            EventBus.Broadcast("hidden-changed", s);
            return s;
        }
    }

    // An Undo of a Delete from source takes its unsubscribes back first, in one step against the drain
    // (WorkshopUnsubQueue.Withdraw): one the drain is already sending makes it too late. Then nothing changes, the batch stays
    // on the stack and the words say so, never the item shown back while Steam unsubscribes it; Undo again once Steam has
    // answered brings it back and subscribes it again. Guard: test-steam-signin.sh § 3 i. "an Undo while the Steam client is
    // unsubscribing it"
    // `client`: as Trash's
    public static UndoResult Undo(string? client = null)
    {
        UndoBatch? batch;
        WorkshopUnsubQueue.Withdrawal w = default!;
        string? backAs = null;
        List<string> named = [];
        ScreensUndo? choice = null;
        lock (_playlistOp) // a delete still taking its playlist off the bars is over first
        {
            using var _ = HoldPlaylistOp();
            lock (_undoLock)
            {
                if (_undo.Count == 0) return new(false, 0, null);
                batch = _undo[^1];
                if (batch.Hidden is { } h)
                {
                    // the step goes only once its write landed: a write that failed (the file unreadable) leaves it for the next Undo
                    var s = HiddenItems.Change(h.Scope, new Dictionary<string, HiddenItems.Entry>(), h.Keys.Select(k => k.Key));
                    _undo.RemoveAt(_undo.Count - 1); _undoVersion++;
                    EventBus.Broadcast("hidden-changed", s);
                    return new(true, h.Keys.Count, h.Keys[0].Title, Kind: "hide");
                }
                if (batch.Screens is { } sc)
                {
                    // as a Hide's; a wallpaper gone from the library takes its step along
                    bool here = LibraryStore.GetMeta(sc.Path) != null;
                    if (here && !LibraryService.RestorePerScreen(sc.Path, sc.Was)) return new(false, 0, sc.Title, $"Couldn't undo: {sc.Title}'s settings can't be read or written", "screens");
                    _undo.RemoveAt(_undo.Count - 1); _undoVersion++;
                    if (!here) return new(false, 0, sc.Title, $"{sc.Title} isn't in the library any more", "screens");
                    choice = sc;
                }
                else if (batch.Playlist is { } pu)
                {
                    // the step goes only once the playlist is back: one that failed (the disk) stays for the next Undo, unless its
                    // file is gone from the trash (it would block every step under it): another process brought it back, say
                    try { backAs = PlaylistService.Restore(pu.KeptFile, pu.Name); }
                    catch (Exception e)
                    {
                        if (!File.Exists(pu.KeptFile) && !LibraryService.IsSymlink(pu.KeptFile))
                        {
                            _undo.RemoveAt(_undo.Count - 1); _undoVersion++;
                            return new(false, 0, null, $"Can't bring back the playlist \"{pu.Name}\": it isn't in the trash any more", "playlist");
                        }
                        return new(false, 0, null, $"Couldn't bring back the playlist \"{pu.Name}\": {e.Message}", "playlist");
                    }
                    _undo.RemoveAt(_undo.Count - 1); _undoVersion++;
                }
                else w = WorkshopUnsubQueue.Withdraw(batch.Items.Select(i => i.WorkshopId).OfType<string>());
                if (backAs == null && choice == null && w.Sending.Count > 0)
                {
                    var title = batch.Items.FirstOrDefault(i => i.WorkshopId == w.Sending[0])?.Title;
                    Console.WriteLine($"workshop: undo of {string.Join(", ", w.Sending)}: too late, its unsubscribe is out — nothing changed");
                    return new(false, 0, null, w.Sending.Count == 1 && title != null
                        ? $"Too late to undo: Steam is unsubscribing {title} right now. Undo again in a moment to get it back and subscribe it again."
                        : "Too late to undo: Steam is unsubscribing them right now. Undo again in a moment to get them back and subscribe them again.");
                }
                if (backAs == null && choice == null) { _undo.RemoveAt(_undo.Count - 1); _undoVersion++; }
            }
            if (choice != null)
            {
                ScreensChanged(choice.Path);
                return new(true, 1, choice.Title, Kind: "screens", Paths: [choice.Path]);
            }
            if (backAs != null)
            {
                TrashedPlaylists.DropEmpty(batch.BatchDir);
                LiascapePlayerProgram.MovePoint(batch.Playlist!.PointKey, LiascapePlayerProgram.KeyOf(backAs)); // before the bars' keys change
                // each bar that was saved as it is that playlist again, while it is still unsaved (another load since keeps its own)
                named = NameBars(batch.Playlist.Bars, string.IsNullOrWhiteSpace, backAs);
                PlacesBack(batch.Playlist.PointKey, backAs, named);
            }
        }
        if (backAs != null)
        {
            BarsNamed(named, null);
            EventBus.Broadcast("tray-changed", new { });
            return new(true, 1, backAs, Kind: "playlist");
        }
        var (back, left, taken) = RestoreUndo(batch, w.Unsubscribed, client);
        if (back.Count == 0 && left.Count == 0)
            return new(false, 0, null, batch.Items.Any(i => LibraryTrash.Holds(batch.BatchDir, i.VideoPath)) && Directory.Exists(batch.BatchDir)
                ? batch.Items.Count == 1 ? $"{batch.Items[0].Title} is in your library again. The copy you deleted is in Settings, under Deleted wallpapers and playlists"
                    : "They are in your library again. The copies you deleted are in Settings, under Deleted wallpapers and playlists"
                : batch.Items.Count == 1 ? $"Can't restore {batch.Items[0].Title}: its files aren't in the trash any more" : "Can't restore them: their files aren't in the trash any more");
        return new(back.Count > 0, back.Count, back.FirstOrDefault()?.Title, Paths: back.Select(i => i.VideoPath).ToList(), Failed: left.Select(i => (i, taken.Contains(i))).ToList());
    }

    // Where a delete's wallpapers were on a bar, for a restore from the trash's list: `was` the bar before it left them out,
    // `began` as it was when the delete began (the page may have saved its bar without them since). With the ones deleted from that
    // bar earlier in their places too. null: none was on it.
    private static LibraryTrash.BarPlaces? PlacesOn(string target, CustomPlaylist? was, CustomPlaylist? began, HashSet<string> del, string batchDir)
    {
        var at = was == null ? null : LibraryTrash.BarPlaces.Of(was, del);
        if (began != null && LibraryTrash.BarPlaces.Of(began, del) is { Items.Count: > 0 } first)
            at = at == null || (at.Items.Count == 0 && !first.Same(was)) ? first
                : first.Same(was) ? at with { Items = at.Items.Union(first.Items).ToList(), Order = LibraryTrash.Into(at.Order, first.Order, del.Contains) } : at;
        if (at is not { Items.Count: > 0 }) return null;
        var bar = new CustomPlaylist { Name = at.Name, VideoPaths = at.Order };
        // the last delete's are nearly always this bar's; only another bar's mean a look at more of them
        var before = LibraryTrash.PlacesBefore(batchDir, target).Take(1).FirstOrDefault(b => b.Same(bar, del));
        if (before == null)
        {
            var earlier = LibraryTrash.PlacesBefore(batchDir, target).Skip(1).ToList();
            var gone = LibraryTrash.GoneOf(earlier, del);
            before = earlier.FirstOrDefault(b => b.Same(bar, del, gone));
        }
        return before == null ? at : at with { Order = LibraryTrash.Into(at.Order, before.Order, _ => true) };
    }

    // ---- deleted wallpapers and saved playlists picked from the trash (Settings → Deleted wallpapers and playlists;
    // Helpers/LibraryTrash.cs, Helpers/TrashedPlaylists.cs) ----
    // `Waits`: its files come once Steam has downloaded it again. `Gone`: it wasn't in the trash any more (a second click, another
    // window), which is no failure to show
    [ApiShape] public sealed record TrashRestored(string Batch, string Source, string Key, string Title, string VideoPath, bool Waits);
    [ApiShape] public sealed record TrashKept(string Batch, string Source, string Key, string Title, string Reason, bool Gone);
    [ApiShape] public sealed record PlaylistRestored(string Batch, string Name);
    [ApiShape] public sealed record PlaylistKept(string Batch, string Name, string Reason, bool Gone);
    [ApiShape] public sealed record TrashRestoreAnswer(List<TrashRestored> Restored, List<TrashKept> Failed,
        List<PlaylistRestored> RestoredPlaylists, List<PlaylistKept> FailedPlaylists, ServerHost.UndoDepthAnswer Undo);

    private const int TurnMs = 300; // a restore's hold of the playlists' lock

    // Each picked wallpaper back as an Undo of its delete brings it, but never over one the library has by now
    // (LibraryTrash.Restore). Its unsubscribe is taken back first, one Steam already carried out is undone (subscribed again), and
    // it leaves the Undo step it was in, if this run made it: that Undo then brings back only the rest.
    // `client`: as Trash's. Guard: scripts/test-trash-view.sh
    // In turns: hundreds of wallpapers take seconds (each writes its index), and every delete, rename, save and Undo waits for the
    // playlists' lock, another process's only 3 s before it goes on without it. After each turn the bars hold what is back and the
    // trash the rest with its places, as after a restore of that many; the next one reads both again. Guard: scripts/test-trash-view.sh § renamed "a long restore"
    // Playlists with wallpapers: what went last comes back first, as Undo after Undo would, so each finds the bar as its delete
    // left it (a bar's name is what tells a wallpaper its bar). Guard: scripts/test-saved-playlists.sh § trash
    public static TrashRestoreAnswer RestoreTrashed(IEnumerable<LibraryTrash.Id> ids, IEnumerable<string> playlists, string? client)
    {
        var restoredPlaylists = new List<PlaylistRestored>();
        var failedPlaylists = new List<PlaylistKept>();
        var lists = new Queue<(string Batch, DateTime At)>(playlists.Distinct()
            .Select(b => (b, TrashedPlaylists.Look(b)?.Row.DeletedAt ?? DateTime.MinValue)).OrderByDescending(p => p.Item2));
        var batches = ids.Distinct().GroupBy(i => i.Batch!).ToList();
        if (lists.Count > 0) batches = batches.OrderByDescending(b => LibraryTrash.DeletedAt(b.First())).ToList();
        var restored = new List<TrashRestored>();
        var failed = new List<TrashKept>();
        var back = new List<LibraryItem>();
        var bars = new List<string>();
        var again = new List<string>(); // Workshop ids to subscribe again
        var turn = Stopwatch.StartNew(); // since anyone else could last have the playlists' lock
        int told = 0;
        void Tell(string? but)
        {
            if (back.Count > told) TellBack(back.Skip(told).ToList(), bars, but);
            told = back.Count;
            bars.Clear();
        }
        foreach (var batch in batches)
        {
            while (lists.TryPeek(out var next) && next.At > LibraryTrash.DeletedAt(batch.First())) RestorePlaylist(lists.Dequeue().Batch, restoredPlaylists, failedPlaylists);
            var dir = LibraryTrash.BatchDir(batch.Key);
            WaitFilled(dir);
            var waiting = new Queue<LibraryTrash.Id>(batch);
            while (waiting.Count > 0)
            {
                var here = new List<LibraryItem>();
                var onto = new List<(string Target, CustomPlaylist? Was)>();
                lock (_playlistOp) // no rename between the places being read and the bars getting them (NamePlaces)
                {
                    using var held = HoldPlaylistOp();
                    var saved = LibraryTrash.LoadPlaces(dir); // before its last item takes the file with it
                    do
                    {
                        var id = waiting.Dequeue();
                        void Stays(string title, string reason, bool gone = false) => failed.Add(new(id.Batch!, id.Source!, id.Key!, title, reason, gone));
                        var look = LibraryTrash.LookAt(id);
                        if (look.Gone) { Stays(look.Title, "It isn't in the trash any more.", gone: true); continue; }
                        if (look.Blocked != null) { Stays(look.Title, look.Blocked); continue; } // its unsubscribe stays as it is
                        var w = look.WorkshopId is { } wid ? WorkshopUnsubQueue.Withdraw([wid]) : new([], []);
                        if (w.Sending.Count > 0) { Stays(look.Title, "Steam is unsubscribing it right now. Try again in a moment."); continue; }
                        var r = LibraryTrash.Restore(id);
                        if (r.Item is not { } item)
                        {
                            // as an Undo that can't put the item back (RestoreUndo): what Steam carried out stays so until it is back
                            foreach (var x in w.Unsubscribed) WorkshopUnsubQueue.Block(x);
                            Stays(look.Title, r.Why ?? "It isn't in the trash any more.", r.Gone);
                            continue;
                        }
                        here.Add(item);
                        if (look.WorkshopId is { } subscribe && (w.Unsubscribed.Count > 0 || r.SteamRemoved)) again.Add(subscribe);
                        restored.Add(new(id.Batch!, id.Source!, id.Key!, look.Title, item.VideoPath, r.SteamRemoved));
                    } while (waiting.Count > 0 && turn.ElapsedMilliseconds < TurnMs);
                    back.AddRange(here);
                    var paths = here.Select(i => i.VideoPath).ToHashSet(StringComparer.Ordinal);
                    foreach (var p in paths) _trashed.TryRemove(p, out _);
                    OutOfSteps(paths);
                    // onto a bar that is still the one the wallpaper was on: days later, in this run too, another playlist may be loaded
                    foreach (var (target, places) in saved)
                    {
                        var (was, now) = PlaylistService.UpdateState(target, bar =>
                        {
                            if (bar == null || !places.Same(bar)) return null;
                            var with = LibraryTrash.Into(bar.VideoPaths, places.Order, p => paths.Contains(p) && places.Items.Contains(p));
                            return with.Count == bar.VideoPaths.Count ? null : new CustomPlaylist { VideoPaths = with, Settings = bar.Settings, Name = bar.Name };
                        });
                        if (now != null) onto.Add((target, was));
                    }
                    ForLinks(here, onto);
                }
                foreach (var (target, was) in onto)
                {
                    ApplyBar(target, was);
                    if (!bars.Contains(target)) bars.Add(target);
                }
                if (turn.ElapsedMilliseconds < TurnMs) continue;
                // told now, the page that asked too: a bar it saves meanwhile must have these already
                Tell(null);
                Thread.Sleep(20); // who waits for either lock gets it (FileLock looks every 5 ms)
                turn.Restart();
            }
        }
        while (lists.TryDequeue(out var left)) RestorePlaylist(left.Batch, restoredPlaylists, failedPlaylists);
        Tell(client);
        foreach (var i in back) if (i.WorkshopId is { } wid) SteamTodo.DropUnsubscribe(wid);
        SubscribeAgain(again.Distinct().ToList(), back);
        return new(restored, failed, restoredPlaylists, failedPlaylists, UndoDepth());
    }

    // One picked playlist back under its own name, as an Undo of its delete brings it (its resume points, the bars, the tray), but
    // never beside another of that name; its Undo step goes. Days may have passed: a bar gets the name back only while it is
    // unsaved and still holds something of what it had, never one filled with something else since.
    private static void RestorePlaylist(string batch, List<PlaylistRestored> restored, List<PlaylistKept> failed)
    {
        string dir = TrashedPlaylists.BatchDir(batch), name;
        List<string> named = [];
        lock (_playlistOp)
        {
            using var _ = HoldPlaylistOp();
            void Stays(string n, string why, bool gone = false)
            {
                if (!gone) Console.WriteLine($"playlists: restore: \"{n}\" ({batch}) stays in the trash: {why}");
                failed.Add(new(batch, n, why, gone));
            }
            if (TrashedPlaylists.Look(batch) is not { } look) { Stays("", "It isn't in the trash any more.", gone: true); return; }
            name = look.Row.Name;
            if (look.Row.Blocked is { } blocked) { Stays(name, blocked); return; }
            try
            {
                if (!PlaylistService.RestoreAs(TrashedPlaylists.FileIn(dir), name)) // saved by another process this moment
                { Stays(name, TrashedPlaylists.Look(batch)?.Row.Blocked ?? "Another playlist has its name now."); return; }
            }
            catch (Exception e) when (e is IOException or UnauthorizedAccessException) { Stays(name, $"It couldn't be moved: {e.Message}"); return; }
            TrashedPlaylists.DropEmpty(dir);
            lock (_undoLock) if (_undo.RemoveAll(b => b.Playlist != null && b.BatchDir == dir) > 0) _undoVersion++;
            LiascapePlayerProgram.MovePoint(TrashPoint(dir), LiascapePlayerProgram.KeyOf(name)); // before the bars' keys change
            named = look.Bars.Where(b => PlaylistService.NameState(b.Key, string.IsNullOrWhiteSpace, name,
                now => b.Value is not { Count: > 0 } ? now.Count == 0 : now.Any(p => p != null && b.Value.Contains(p)))).Select(b => b.Key).ToList();
            PlacesBack(TrashPoint(dir), name, named);
            restored.Add(new(batch, name));
            Console.WriteLine($"playlists: restore: \"{name}\" is back from the trash");
        }
        BarsNamed(named, null);
        EventBus.Broadcast("tray-changed", new { });
    }

    // The restored wallpapers out of every Undo step: one deleted more than once has a copy in each, and the user chose this one, so
    // no Undo may put another over it (LibraryTrash.Supersede says the same to other processes); those copies stay in the trash's
    // list. Guard: scripts/test-trash-view.sh § copies
    private static void OutOfSteps(HashSet<string> paths)
    {
        var keys = paths.Select(LibraryStore.Locate).ToHashSet();
        bool Out(string path) => LibraryStore.Locate(path) is { } l && keys.Contains(l);
        List<(string Path, int Index)> Left(List<(string Path, int Index)> from) => from.Where(x => !Out(x.Path)).ToList();
        lock (_undoLock)
        {
            for (int at = _undo.Count - 1; at >= 0; at--)
            {
                var b = _undo[at];
                var left = b.Items.Where(i => !Out(i.VideoPath)).ToList();
                if (left.Count == b.Items.Count) continue;
                if (left.Count == 0) _undo.RemoveAt(at);
                else _undo[at] = b with { Items = left, FromPlaylist = Left(b.FromPlaylist), FromScreens = b.FromScreens?.ToDictionary(s => s.Key, s => Left(s.Value), StringComparer.Ordinal) };
                _undoVersion++;
            }
        }
    }

    // What an Undo couldn't bring back stays a step of its own, so Undo tries it again. On top at first: the next press is the
    // retry. One that fails again with nothing back goes under the older steps, or an item that can never come back (its saved
    // entry torn) would keep every older delete from being undone. Guard: scripts/test-item-actions.sh § undo fails
    private static void StepLeft(UndoBatch batch, List<LibraryItem> left, bool anyBack)
    {
        var paths = left.Select(i => i.VideoPath).ToHashSet(StringComparer.Ordinal);
        List<(string Path, int Index)> Left(List<(string Path, int Index)> from) => from.Where(x => paths.Contains(x.Path)).ToList();
        var rest = batch with { Items = left, FromPlaylist = Left(batch.FromPlaylist), Tried = true,
            FromScreens = batch.FromScreens?.ToDictionary(s => s.Key, s => Left(s.Value), StringComparer.Ordinal) };
        lock (_undoLock) { _undo.Insert(batch.Tried && !anyBack ? 0 : _undo.Count, rest); _undoVersion++; }
    }

    // The items that came back, into one bar where the trash found them (`gone`). One still in the trash that stood before them
    // leaves its place out, so it goes back in front of them once an Undo brings it. `places`: the batch's own for that bar. While it is
    // still that bar they go beside their neighbours there: a number counts without the ones deleted before, which a restore from the
    // trash's list may have put back since. On another bar the number is all there is. A bar that changed joins `onto`,
    // with what it was: its running rotation is told once the playlists' lock is let go (ApplyBar).
    // Guard: scripts/test-item-actions.sh § undo fails, scripts/test-trash-view.sh § other bar "Undo"
    private static void PutBack(string target, List<(string Path, int Index)> gone, HashSet<string> backPaths, LibraryTrash.BarPlaces? places, List<(string Target, CustomPlaylist? Was)> onto)
    {
        if (!gone.Any(x => backPaths.Contains(x.Path))) return;
        var (was, now) = PlaylistService.UpdateState(target, bar =>
        {
            if (bar == null) return null;
            var paths = places?.Same(bar) == true ? LibraryTrash.Into(bar.VideoPaths, places.Order, p => backPaths.Contains(p) && gone.Any(x => x.Path == p))
                : new List<string>(bar.VideoPaths);
            int missing = 0;
            foreach (var (p, i) in gone.OrderBy(x => x.Index))
                if (!backPaths.Contains(p)) { if (!paths.Contains(p)) missing++; }
                // (two can have one number: a place from before the delete, and one from a bar saved while it ran)
                else if (!paths.Contains(p)) paths.Insert(Math.Clamp(i - missing, 0, paths.Count), p);
            return paths.SequenceEqual(bar.VideoPaths) ? null : new CustomPlaylist { VideoPaths = paths, Settings = bar.Settings, Name = bar.Name };
        });
        if (now != null) onto.Add((target, was));
    }

    // Puts a trash batch's items back: the ones that came back, and the ones still in the trash (LibraryService.RestoreBatch),
    // which nothing below treats as back, `Taken` the ones of these whose name another item has. `unsubscribed`: the ids Undo
    // took back that Steam had unsubscribed already (WorkshopUnsubQueue.Withdraw)
    private static (List<LibraryItem> Back, List<LibraryItem> Left, List<LibraryItem> Taken) RestoreUndo(UndoBatch batch, IReadOnlyCollection<string> unsubscribed, string? client)
    {
        List<LibraryItem> Of(HashSet<(string, string)> k) => batch.Items.Where(i => LibraryStore.Locate(i.VideoPath) is { } l && k.Contains(l)).ToList();
        List<LibraryItem> back, left;
        HashSet<(string Source, string Key)> takenKeys;
        var onto = new List<(string Target, CustomPlaylist? Was)>(); // the bars that changed
        lock (_playlistOp) // as RestoreTrashed
        {
            using var held = HoldPlaylistOp();
            var places = LibraryTrash.LoadPlaces(batch.BatchDir); // before its last item takes the file with it
            (var keys, takenKeys, var emptied) = LibraryService.RestoreBatch(batch.BatchDir,
                batch.Items.Select(i => LibraryStore.Locate(i.VideoPath)).OfType<(string, string)>().ToHashSet());
            back = Of(keys);
            // one restored from the trash meanwhile, or of which another copy was (another process: this one takes it out of the step),
            // is no Undo's any more
            left = emptied ? [] : batch.Items.Except(back).Where(i => LibraryTrash.Holds(batch.BatchDir, i.VideoPath, forUndo: true)).ToList();
            // back into the playlist and each screen's own bar where they were (live — a running rotation picks them up again)
            var backPaths = back.Select(i => i.VideoPath).ToHashSet(StringComparer.Ordinal);
            foreach (var p in backPaths) _trashed.TryRemove(p, out _);
            try
            {
                PutBack("all", batch.FromPlaylist, backPaths, places.GetValueOrDefault("all"), onto);
                foreach (var (id, gone) in batch.FromScreens ?? []) PutBack(id, gone, backPaths, places.GetValueOrDefault(id), onto);
                ForLinks(back, onto);
            }
            // after the bars, or another page's Undo could put the rest into them first, out of order; before the pages are told below:
            // they read the Undo count then
            finally { if (left.Count > 0) StepLeft(batch, left, back.Count > 0); }
        }
        // one trashed before its Steam library moved; any other link it repairs has its pages, rotation and facts told below
        bool followed = LibraryService.FollowMovedLinks(SettingsService.Load().WorkshopFolder).Count > 0;
        foreach (var (target, was) in onto) ApplyBar(target, was);
        var bars = onto.Select(b => b.Target).ToList();
        TellBack(back, bars, client, followed);
        if (followed) LibraryFactsOps.Kick("moved");
        // undoing a "Delete from Source" un-queues the unsubscribe (a no-op for a plain delete), like the old app — and one
        // Steam already carried out is undone too: subscribed again (else the item comes back while Steam deletes its folder)
        // An item still in the trash: an unsubscribe Steam hadn't done yet stays taken back, since the user asked for the item
        // again and Steam would delete the folder its library link points to. One Steam had done stays done until the item is
        // back: blocked again as it was, which keeps auto-import off Steam's leftover folder and has the Undo that brings it
        // back subscribe it. Guard: scripts/test-steam-signin.sh § 2 "an Undo that can't put the item back"
        var resub = new List<string>();
        foreach (var i in back.Concat(left))
        {
            if (i.WorkshopId is not string wid) continue;
            if (unsubscribed.Contains(wid) && !resub.Contains(wid))
            {
                if (back.Contains(i)) resub.Add(wid); else WorkshopUnsubQueue.Block(wid);
            }
            SteamTodo.DropUnsubscribe(wid); // its unsubscribe still waited in the Steam to-do: nothing to click any more
        }
        SubscribeAgain(resub, back);
        return (back, left, Of(takenKeys));
    }

    // A wallpaper that came back for a link in the library's other Workshop folder, which led nowhere and is gone
    // (LibraryTrash.DropDeadOther), stands where the bars had that link. Guard: scripts/test-trash-view.sh § link in its place
    private static void ForLinks(List<LibraryItem> back, List<(string Target, CustomPlaylist? Was)> onto)
    {
        var now = new Dictionary<(string, string), string>();
        foreach (var i in back)
            if (LibraryStore.Locate(i.VideoPath) is { } at && LibraryTrash.OtherOf(at.Source, at.Key) is { } other && !LibraryTrash.There(LibraryStore.ItemDir(other))) now[other] = i.VideoPath;
        if (now.Count == 0) return;
        foreach (var target in AllBars())
        {
            var (was, bar) = PlaylistService.UpdateState(target, b =>
            {
                var with = b?.VideoPaths.Select(p => LibraryStore.Locate(p) is { } l && now.TryGetValue(l, out var its) ? its : p).ToList();
                return b == null || with!.SequenceEqual(b.VideoPaths) ? null : new CustomPlaylist { VideoPaths = with!.Distinct().ToList(), Settings = b.Settings, Name = b.Name };
            });
            if (bar != null && !onto.Any(o => o.Target == target)) onto.Add((target, was));
        }
    }

    // Wallpapers back in the library, told: `bars`, the playlist bars that got them back; `client`: as Trash's; `followed`: links
    // of other wallpapers were repaired too
    private static void TellBack(List<LibraryItem> back, List<string> bars, string? client, bool followed = false)
    {
        // a base scene back: its presets play again (the rotation's `skip` flags)
        if (followed || PresetsOf(back).Count > 0) LiascapePlayerProgram.PushItems();
        // the cards come back in every open page (the one that undid too: its own read comes back equal).
        // Guard: probe-settings bg:removedOutside
        EventBus.Broadcast("library-synced", new Events.LibrarySynced(0));
        foreach (var target in bars) SayBar(target, client); // after the library: a tile's picture is asked for first
        PreviewBackfill.Kick("restored"); // their clips went with them (ClipStore.ForgetUnder)
    }

    // Steam had carried these unsubscribes out: undone too, in the background
    private static void SubscribeAgain(List<string> ids, List<LibraryItem> back)
    {
        if (ids.Count == 0) return;
        var titles = new Dictionary<string, string>();
        foreach (var i in back) if (i.WorkshopId is { } wid) titles.TryAdd(wid, i.Title);
        _ = Task.Run(async () =>
        {
            try
            {
                var msg = await WorkshopDownloader.ResubscribeAsync(ids, SettingsService.Load(), CancellationToken.None, titles);
                if (msg != null) EventBus.Broadcast("unsub-progress", new Events.UnsubProgressEnd(0, 0, "", true, ids.Count, msg));
            }
            catch (Exception e) { Console.WriteLine($"workshop: re-subscribing after undo failed: {e.Message}"); }
        });
    }

    public static ServerHost.UndoDepthAnswer UndoDepth() { lock (_undoLock) return new(_undo.Count, _undoVersion); }
    public static void PurgeTrash() => LibraryService.CleanTrash();

    // ---- the caches Settings → Housekeeping can clear ----
    // Each category is one folder of copies the app makes again on demand, under the cache dir its WRITER uses: the
    // backend's own under ~/.cache/liascape (ServerHost.PreviewCacheDir, WallpaperEngineScraper.GifThumbCacheDir,
    // ClipStore.Dir), the player's under $XDG_CACHE_HOME/liascape (else ~/.cache/liascape). A clear deletes only the
    // regular files directly in a category's folder (never a symlink, a subfolder or the folder itself, and never a
    // folder that is itself a link), and `Only` narrows a folder other files share (the logs sit beside settings-free
    // dev folders: history-*, src, we-ref), so nothing else there is in its reach. `Busy` names the files a writer is still making: they are neither counted nor deleted, so a
    // clear mid-write never breaks the writer (each writes a temporary name and renames it into place). The ids are the
    // UI's (Settings.tsx CACHE_LINES). Guard: scripts/test-cache-clear.sh; probe-settings cache:*
    public sealed record CacheCategory(string Id, Func<string> Dir, Func<string, bool> Busy, Func<string, bool>? Only = null);
    // a log's name: `<name>.log` (being written: emptied in place, its writer appends on) or a rotated `<name>.log.<n>` (deleted)
    private static bool IsLog(string f) { var n = Path.GetFileName(f); int i = n.LastIndexOf(".log", StringComparison.Ordinal);
        return i > 0 && (i + 4 == n.Length || (n[i + 4] == '.' && n.Length > i + 5 && n[(i + 5)..].All(char.IsAsciiDigit))); }
    private static bool IsCurrentLog(string f) => f.EndsWith(".log", StringComparison.Ordinal);
    private static string HomeCache => Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.UserProfile), ".cache", "liascape");
    private static string PlayerCache => Path.Combine(
        Environment.GetEnvironmentVariable("XDG_CACHE_HOME") is { Length: > 0 } x ? x
            : Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.UserProfile), ".cache"), "liascape");
    public static readonly CacheCategory[] CacheCategories =
    [
        // the /still frames and trimmed /anim GIFs of every card, Browse and Library: an extraction in flight owns its output
        // and its temporaries (ServerHost.Extracting)
        new("thumbs", () => ServerHost.PreviewCacheDir, ServerHost.Extracting),
        // the Wallpaper Engine folder's still frames for Browse (ffmpeg writes `<id>.jpg.tmp`, then renames)
        new("we-thumbs", () => WallpaperEngineScraper.GifThumbCacheDir, f => f.EndsWith(".tmp", StringComparison.Ordinal)),
        // the cards' video preview clips (ClipStore: an encode writes `<clip>.mp4.tmp`; ClipBusy keeps its item's `.src`)
        new("clips", () => ClipStore.Dir, f => f.EndsWith(".tmp", StringComparison.Ordinal)),
        // the scene loudness estimator's per-sound-file readings (`<hash>.json`, written as `<hash>.tmp<pid>`): gone, the next
        // estimate decodes each file again; the scenes' saved loudness (index.json) stays
        new("scene-loudness", () => Path.Combine(PlayerCache, "scene-loudness"), f => Path.GetExtension(f).StartsWith(".tmp", StringComparison.Ordinal)),
        // album art the scene worker fetched for media-aware scenes (curl writes `<hash>.part`, then renames)
        new("media-art", () => Path.Combine(PlayerCache, "media-art"), f => f.EndsWith(".part", StringComparison.Ordinal)),
        // the LWE core's shader text work (`<hash>.<kind>`, written as `….<pid>.<n>.tmp`): a missing entry is a miss that
        // redoes the work (docs/player/modules/scene-lwe-core.md § Shader cache)
        new("shaders", () => Path.Combine(PlayerCache, "lwe-shaders"), f => f.EndsWith(".tmp", StringComparison.Ordinal)),
        // the app's debug logs, directly in ~/.cache/liascape: every writer appends (the player's serve log too:
        // LiascapePlayerClient.Spawn), so a current log is emptied in place and its writer carries on at the new end
        new("logs", () => HomeCache, _ => false, IsLog),
    ];
    public static CacheCategory? CacheCategoryOf(string id) => Array.Find(CacheCategories, c => c.Id == id);

    // the files a clear of `c` would delete now: regular files directly in its folder, not busy. A clip item's `.src` (its
    // source path, read when the clip is made and swept) stays while one of its clips is still being encoded.
    private static List<FileInfo> CacheFiles(CacheCategory c)
    {
        var d = new DirectoryInfo(c.Dir());
        try { if (!d.Exists || d.LinkTarget != null) return []; } catch { return []; }
        FileInfo[] all;
        try { all = d.GetFiles(); } catch { return []; }
        var files = all.Where(f => (f.Attributes & FileAttributes.ReparsePoint) == 0 && !c.Busy(f.FullName) && (c.Only?.Invoke(f.FullName) ?? true)).ToList();
        if (c.Id == "clips")
        {
            var encoding = all.Where(f => c.Busy(f.FullName)).Select(f => f.Name.Split('_')[0]).ToHashSet();
            files.RemoveAll(f => f.Name.EndsWith(".src", StringComparison.Ordinal) && encoding.Contains(Path.GetFileNameWithoutExtension(f.Name)));
        }
        return files;
    }

    public sealed record CacheSize(string Id, long Bytes, int Count);
    public static CacheSize SizeOf(CacheCategory c)
    {
        long bytes = 0; int count = 0;
        foreach (var f in CacheFiles(c))
            try { bytes += f.Length; count++; } catch { }
        return new(c.Id, bytes, count);
    }

    // FreedBytes / Count: what this clear deleted; Bytes: what the category still holds (a file a writer finished meanwhile)
    public sealed record CacheCleared(string Id, long FreedBytes, int Count, long Bytes);
    private static readonly object _cacheClearLock = new();
    public static List<CacheCleared> ClearCaches(IEnumerable<CacheCategory> cats)
    {
        lock (_cacheClearLock)
            return cats.Select(c =>
            {
                long freed = 0; int count = 0;
                foreach (var f in CacheFiles(c))
                    try
                    {
                        long n = f.Length;
                        if (c.Id == "logs" && IsCurrentLog(f.FullName))
                            using (var s = new FileStream(f.FullName, FileMode.Open, FileAccess.Write, FileShare.ReadWrite | FileShare.Delete)) s.SetLength(0);
                        else f.Delete();
                        freed += n; count++;
                    }
                    catch { }
                return new CacheCleared(c.Id, freed, count, SizeOf(c).Bytes);
            }).ToList();
    }
}
