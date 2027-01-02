using System;
using System.Collections.Generic;
using System.IO;
using System.Linq;
using System.Threading.Tasks;
using Liascape.Models;
using Liascape.Player;

namespace Liascape.Helpers;

// The backend's playback entry points (apply, next / previous / random, stop, restore, pause, mute, volume, the live
// settings): each one a request to liascape-player, queued through LiascapePlayerMedia (.claude/rules/backend/player-adapter.md).
public static class PlayerHelper
{
    private static readonly object _lock = new();
    private static bool _isMuted;
    private static bool _autoMuted;
    private static bool _userMuted;

    public static bool IsPlaying => LiascapePlayerMedia.IsPlaying();

    public static bool IsUserMuted => _userMuted;
    public static bool IsMuted => _isMuted;

    // The user's own mute, kept across restarts while it holds (auto-mute never lifts it): "true" | "false" (unmuted), no
    // file = never said. liascape-player reads it as it restores what played (src/player/src/snapshot.rs user_mute): a mute
    // or unmute while it was away holds from its first sound, the app closed too.
    private static string UserMuteStatePath => Path.Combine(AppDirs.Config, "user_mute.state");

    public static Action<string>? OnSceneCrashed;
    // the VRAM guard stopped a scene (path, used MiB, limit MiB, the UI's text)
    public static Action<string, double, double, string>? OnSceneVramStoppedCb;
    // why no scene can play here (ScenesBlockedReason), or null once they can again
    public static Action<string?>? OnScenesBlockedCb;
    // the low-VRAM hold's message (VramHoldMessage) while it holds, null once it let go
    public static Action<string?>? OnVramHoldCb;
    // the sink (EventBus: WS `wallpaper-changed`); announce through AnnounceWallpaper, which counts every announcement
    // (path, target: "all" or the screen id it shows on)
    public static Action<string?, string>? OnWallpaperChanged;
    private static readonly object _announceLock = new();
    private static int _announced;
    // how many wallpaper-changed went out: a late answer checks it to never overwrite a newer announcement
    public static int WallpaperAnnouncements { get { lock (_announceLock) return _announced; } }
    public static void AnnounceWallpaper(string? path, string target = "all") => AnnounceWallpaperIf(path, -1, target);
    // `since` ≥ 0: only while no announcement went out after WallpaperAnnouncements read `since` (checked and sent under one
    // lock, so a switch can't announce between them). The sink never blocks (Broadcast queues).
    public static bool AnnounceWallpaperIf(string? path, int since, string target = "all")
    {
        lock (_announceLock)
        {
            if (since >= 0 && _announced != since) return false;
            _announced++;
            OnWallpaperChanged?.Invoke(path, target);
            return true;
        }
    }

    // `send` (never blocking) while no announcement went out after WallpaperAnnouncements read `since`. → whether it ran
    public static bool IfNoneAnnounced(int since, Action send)
    {
        lock (_announceLock)
        {
            if (_announced != since) return false;
            send();
            return true;
        }
    }

    public static void LoadUserMuteState()
    {
        try { _userMuted = File.Exists(UserMuteStatePath) && File.ReadAllText(UserMuteStatePath).Trim() != "false"; _isMuted = _userMuted || _autoMuted; }
        catch { }
    }

    public static void Apply(string videoPath) => Apply(videoPath, keepPause: false);

    // Why a user's apply of `videoPath` can't happen (throws with the reason). The same gates for All and a screen.
    // A restore of a saved wallpaper goes through it too: it says why and leaves the session as saved, for the next login with
    // the drive connected.
    public static void CheckApplicable(string videoPath)
    {
        if (MissingReason(videoPath) is string gone) throw new InvalidOperationException(gone);
        // a preset that can't play: its reason, never its plain base scene; a Workshop download Steam left empty: why, never
        // sent to the player (it can't load an empty scene.pkg or a 0-byte video)
        if (UnplayableReason(videoPath) is string unplayable) throw new InvalidOperationException(unplayable);
        // no player binary: the reason, never a queued switch that can't start (a silent black screen)
        if (PlayerStatus.MissingReason() is string missing) throw new InvalidOperationException(missing);
        // scenes play when they're on and the player can (its worker + WE's assets) — else the reason. A crashed one
        // plays too: the user picked it, and a repeat crash only leaves its last frame up (OnSceneBroken); the crash
        // mark keeps it out of rotations (SkipScene). Guard: matrix crash:scene (the click after the mark)
        if (IsScenePath(videoPath) && PlayerStatus.SceneUnavailableReason(SettingsService.Load()) is string why)
            throw new InvalidOperationException(why);
    }

    // Why `path` names no wallpaper that is there (a typo, one moved or deleted, a drive that isn't connected), null when it does:
    // sent to the player it would end what plays, and be the session the next login restores. A library item that links to its
    // file is there while the file is (File.Exists says yes to a dead link). A relative path would name a file in the backend's
    // own folder. Guard: scripts/test-cross-process.sh § nothing there
    public static string? MissingReason(string? path)
    {
        if (string.IsNullOrEmpty(path) || !Path.IsPathRooted(path)) return "Give the wallpaper's absolute path.";
        bool there = Directory.Exists(path);
        try { there = there || (File.Exists(path) && new FileInfo(path).ResolveLinkTarget(returnFinalTarget: true) is not { Exists: false }); }
        catch (IOException) { } // links that lead round in a circle
        return there ? null : $"\"{Path.GetFileName(path.TrimEnd('/'))}\" isn't there: it was moved or deleted, or the drive it is on isn't connected.";
    }

    // a watched folder's item whose file isn't there now: a drive that is away (the next pass removes it when it was deleted)
    internal static bool FileAway(string path) => LibraryStore.GetMeta(path)?.WatchedFrom != null && MissingReason(path) != null;

    // A screen's own wallpaper (Web/ScreenOps.ApplyOn saved the screen as own first): the same gates as Apply, then one
    // switch on that screen's outputs. All's rotation or wallpaper plays on on the screens following All. The screen sync
    // is queued before the switch (one ordered queue), so the screen's group is its own when the switch names it.
    // The screen's own scene rule too, whoever calls (a user's apply checks it first with its own answer; a restore of the
    // screen's saved scene relies on this one). Guard: adapter IT § screens "restore × a screen that doesn't allow scenes"
    public static Task<string?>? ApplyOnScreen(string screenId, string videoPath, bool keepPause = false)
    {
        CheckApplicable(videoPath);
        if (ScreenRules.SceneRefusal(screenId, IsScenePath(videoPath), ScreensService.Load(), LiascapePlayerScreens.ConnectedIds) is string no)
            throw new InvalidOperationException(no);
        Task<string?>? switched;
        lock (_lock)
        {
            _ = LiascapePlayerScreens.Sync(switchFollows: true);
            PlayerProgram.For(screenId).End(); // a single wallpaper replaces the screen's own rotation
            if (!keepPause) LiascapePlayerMedia.QueueNewSession();
            var settings = SettingsService.Load();
            var cfg = TransitionService.CurrentConfig(screenId);
            switched = LiascapePlayerMedia.QueueSwitch(videoPath, settings, cfg.Enabled ? cfg : null, screenId);
            AnnounceWallpaper(videoPath, screenId);
        }
        RecentWallpapers.Note(videoPath);
        return switched;
    }

    // `keepPause`: a user next/prev/random from a pause with "Stay paused when switching" on — the switch plays on the
    // still frames, no new session. Returns the queued switch (its corr, null when the player didn't take it), or null when
    // nothing was queued.
    private static Task<string?>? Apply(string videoPath, bool keepPause)
    {
        CheckApplicable(videoPath);
        Task<string?>? switched;
        lock (_lock)
        {
            // a single wallpaper replaces a rotation: `destroy prog:main` queued before the switch
            LiascapePlayerProgram.End();
            // I1: a new session plays — unless it's a user next/prev/random keeping the pause
            if (!keepPause) LiascapePlayerMedia.QueueNewSession();
            switched = SwitchToFile(videoPath);
        }
        // the tray's Recent: noted here too (not only at its transition.started), outside the lock, so a CLI run that
        // exits right after its switch has noted it
        RecentWallpapers.Note(videoPath);
        return switched;
    }

    // A playlist's effective rotation: its own when it overrides the global one, else the globals'. The maximum comes
    // normalized (never under the minimum) whatever the copy: a /playlist/play body or a hand-edited file reaches the
    // rotation the way a save would have stored it.
    public static (int Interval, bool Advance, int Max, bool SeparateScenes, int ScenesAfter) EffectiveRotation(AppSettings s, PlaylistSettings? p) =>
        p?.OverrideGlobalSettings == true
            ? (p.IntervalSeconds, p.SwitchWhenVideoEnds, AppSettings.RotationMax(p.SwitchWhenVideoEnds, p.IntervalSeconds, p.MaxPlaySeconds),
               p.SeparateSceneTiming, p.SwitchScenesAfterSeconds)
            : (s.GlobalIntervalSeconds, s.GlobalSwitchWhenVideoEnds, AppSettings.RotationMax(s.GlobalSwitchWhenVideoEnds, s.GlobalIntervalSeconds, s.GlobalMaxPlaySeconds),
               s.GlobalSeparateSceneTiming, s.GlobalSwitchScenesAfterSeconds);

    // A playlist's "When the playlist starts again" (§ Playlist start): its own under its override, else the global one.
    public static string EffectiveStart(AppSettings s, PlaylistSettings? p) =>
        p?.OverrideGlobalSettings == true ? p.PlaylistStart : s.GlobalPlaylistStart;

    // The one switch chokepoint: ONE `transition` request (a cut when transitions are off) does the whole switch, a scene
    // too (`kind: scene`, kind-agnostic in the player). A scene that can't play stops playback here (the pickers never
    // hand one over).
    private static Task<string?>? SwitchToFile(string path)
    {
        var settings = SettingsService.Load();
        if (IsScenePath(path) && !PlayerStatus.ScenesPlayable(settings)) { LiascapePlayerMedia.QueueStop(); return null; }
        var cfg = TransitionService.CurrentConfig();
        // with its transition even while paused: the player plays it on the still frames and keeps the pause
        var switched = LiascapePlayerMedia.QueueSwitch(path, settings, cfg.Enabled ? cfg : null); // queued: we may hold _lock
        AnnounceWallpaper(path);
        return switched;
    }

    public static string? QueryCurrentPath() => LiascapePlayerMedia.CurrentPath();

    // the playing video's position (the in-app preview follows it)
    public static double? QueryTimePos() => LiascapePlayerMedia.Query("time_pos");

    // Any of `paths` but `current`, all equally likely; `current` itself only when it is the one there is
    private static string AnyOtherThan(IReadOnlyList<string> paths, string? current)
    {
        var others = paths.Where((p) => p != current).ToList();
        var from = others.Count > 0 ? others : paths;
        return from[Random.Shared.Next(from.Count)];
    }

    // ── Pause × a user switch (next / previous / random: keybind, CLI, /next /prev /random) ──────
    // StayPausedWhenSwitching off (default): a switch made while paused resumes playback first, so it
    // switches with its transition and plays — single and playlist alike. On: the pause stays and the rotation's
    // countdown with it; the player plays the transition on the still frames (A's paused frame → B's first) and
    // leaves B paused on its first frame (`Transitions::plays_on_still_frames`). A rotation never switches while paused.
    // The decision travels with its own switch (never through shared state another Apply could take), and nothing
    // resumes before the switch has a target: a next/random with nothing to switch to leaves the pause alone.
    // Guard: scripts/test-liascape-player-adapter.sh § "a user switch from a pause"
    public static bool IsPausedNow() => LiascapePlayerMedia.IsPlayerPaused();

    // Before a user switch: whether the player is paused, and whether the switch keeps that pause (the setting on)
    private static (bool Paused, bool Keep) PauseOnUserSwitch() =>
        IsPausedNow() ? (true, SettingsService.Load().StayPausedWhenSwitching) : (false, false);

    // A rotation's verb from a pause that doesn't stay: `set player.paused false`, queued ahead of the verb
    private static void ResumeForRotation((bool Paused, bool Keep) p)
    {
        if (p.Paused && !p.Keep) LiascapePlayerMedia.QueueNewSession();
    }

    public static void NextWallpaper()
    {
        var pause = PauseOnUserSwitch();
        if (LiascapePlayerProgram.IsActive) { ResumeForRotation(pause); LiascapePlayerProgram.Next(); return; }
        StepLibrary(forward: true, keepPause: pause.Keep);
    }

    public static void PreviousWallpaper()
    {
        // previous at the rotation's first item does nothing — and leaves a user pause alone (matrix
        // `programHeld × prog:previous`: resuming would be for a switch that cannot happen)
        if (LiascapePlayerProgram.IsActive && LiascapePlayerProgram.PrevIsNoOp()) return;
        var pause = PauseOnUserSwitch();
        if (LiascapePlayerProgram.IsActive) { ResumeForRotation(pause); LiascapePlayerProgram.Prev(); return; }
        StepLibrary(forward: false, keepPause: pause.Keep);
    }

    // A single wallpaper's next / previous: the library's next / previous item in /library's order (the grid's), round
    // from the last to the first, passing over what can't play (IsSkippedPath: a scene while scenes can't play, a crashed
    // one, a preset without its base) and what isn't there (MissingReason). No last session, or a playlist's whose program isn't running: nothing to step from,
    // nothing happens. A library where nothing can play throws why (a 409, never an Apply that fails).
    private static void StepLibrary(bool forward, bool keepPause)
    {
        var settings = SettingsService.Load();
        if (settings.LastSession is not { Playlist: false, Paths: [var from, ..] }) return;
        if (NextLibraryPath(from, forward, settings) is not { } path) return;
        Apply(path, keepPause);
        SettingsService.Update((s) => s.LastSession = new LastSession { Paths = [path] });
    }

    // The library's next / previous playable item after `from` (StepLibrary's rule) for `target` ("all" or a screen's id:
    // its scenes rule too); null = an empty library.
    public static string? NextLibraryPath(string from, bool forward, AppSettings settings, string target = "all")
    {
        var library = LibraryService.LoadAll().Select((i) => i.VideoPath).ToList();
        if (library.Count == 0) return null;
        bool scenesOk = ScenesPlayableOn(target, settings);
        int at = library.IndexOf(from), step = forward ? 1 : -1;
        // one lap at most, from the item after the current one (from the first when the current one left the library)
        int start = at < 0 ? 0 : at + step;
        for (int n = 0; n < library.Count; n++)
        {
            var path = library[((start + step * n) % library.Count + library.Count) % library.Count];
            if (!IsSkippedPath(path, scenesOk) && MissingReason(path) == null) return path;
        }
        throw NothingPlayable(library);
    }

    // next / previous / random on a screen of its own: its program's verb, else its single wallpaper's library step
    // (from what the screen was given). The same pause rule as All's. Guard: adapter IT § "screens: a playlist per screen"
    public static void StepScreen(string screenId, string verb)
    {
        var prog = PlayerProgram.For(screenId);
        if (verb == "prev" && prog.IsActive && prog.PrevIsNoOp()) return;
        var pause = PauseOnUserSwitch();
        if (prog.IsActive)
        {
            ResumeForRotation(pause);
            if (verb == "next") prog.Next(); else if (verb == "prev") prog.Prev(); else prog.Random();
            return;
        }
        var settings = SettingsService.Load();
        var from = ScreensService.Load().Screens.FirstOrDefault(s => s.Id == screenId)?.Session is { Playlist: false, Paths: [var f, ..] }
            ? f : LiascapePlayerMedia.CurrentPath(screenId);
        if (from == null) return;
        var path = verb == "random" ? RandomLibraryPath(from, settings, screenId) : NextLibraryPath(from, verb == "next", settings, screenId);
        if (path == null) return;
        ApplyOnScreen(screenId, path, pause.Keep); // throws when it can't play: the saved session stays what the screen shows
        ScreensService.Update(f => { if (f.Screens.FirstOrDefault(s => s.Id == screenId) is { } s) s.Session = new LastSession { Paths = [path] }; });
    }

    // "Play the playlist" turned off (the tray, `liascape stop-playlist`): the rotation ends and what plays stays, now a
    // single wallpaper, looping. The player's `destroy` sees to the loop: every program item starts with it on, and the
    // armed end switch that turned it off is cancelled, which turns it back on (docs/player/modules/programs.md)
    public static void EndRotation()
    {
        lock (_lock) LiascapePlayerProgram.End();
    }

    public static void Stop()
    {
        LiascapePlayerProgram.Forget(); // `stop` destroys the player's programs itself
        lock (_lock) LiascapePlayerMedia.QueueStop(); // every source ramped out and retired; the player process stays up
        LegacyTakeover.StopDaemons();
    }

    // `liascape restore` (boot / autostart), the `play` key, `toggle-play` from stopped. A player that isn't running is
    // started with its snapshot as a SESSION START (`serve --restore --session-start`): the player brings back what it
    // showed, and each restored program starts per its "When the playlist starts again" by itself (plan § Playlist
    // start: start over → item 1 / a fresh shuffle, the old item never shown; resume → the exact item and position).
    // Whatever the player then shows — a wallpaper (on screen, coming or parked) or a program — IS the session: done
    // (`play` while something plays does nothing). Nothing (first boot, after `stop`, no snapshot) → LastSession
    // replayed: a playlist as the program (`from` = its effective start mode — a Resume finds its point in the player's
    // resume.json), a single wallpaper applied. A `stop` leaves the player an empty snapshot and no program, so a session
    // start after it replays LastSession too: a stop holds only until then. A replay that doesn't happen (nothing in it
    // can play, the player refused or didn't answer) throws with why: `liascape restore` says so and exits 1. Guards:
    // scripts/test-liascape-player-adapter.sh § "a restore whose last session can't play", § "stop → player quit → restore"
    public static void Restore()
    {
        var settings = SettingsService.Load();
        LegacyTakeover.Run();
        if (!LiascapePlayerClient.Shared.EnsureRunning(restore: true, sessionStart: true))
            throw new InvalidOperationException($"liascape-player could not start: {LiascapePlayerClient.Shared.LastError ?? "unknown reason"}");
        AudioMonitor.AfterRestore(settings);
        // a playlist it brought back that a wallpaper picked since replaced: ended, the pick put on
        LiascapePlayerMedia.QueueEssential(LiascapePlayerProgram.EndReplaced).Wait(TimeSpan.FromSeconds(10));
        // each output's group first: what All shows and what each screen of its own shows are asked apart
        LiascapePlayerScreens.Sync().Wait(TimeSpan.FromSeconds(3));
        // every screen of its own is tried whatever All's replay did; each one that didn't come back is said, never an exit 0
        string? allWhy = null;
        List<string> screensWhy = [];
        try { RestoreAll(settings); }
        catch (InvalidOperationException e) { allWhy = e.Message; }
        finally { screensWhy = RestoreScreens(); }
        foreach (var p in PlayerProgram.Known) p.PushMissed(); // a rotation back as it was before an edit nobody could take
        if (allWhy != null || screensWhy.Count > 0)
            throw new InvalidOperationException(string.Join("; ", (allWhy is null ? [] : new[] { allWhy }).Concat(screensWhy)));
    }

    // A screen of its own (connected, in use) that shows nothing gets its saved wallpaper back (Web/ScreenOps.ApplyOn
    // saved it). → why each replay that didn't happen didn't, by the screen's name. Guard: adapter IT § "screens: apply on
    // a screen" (restore)
    private static List<string> RestoreScreens()
    {
        var failed = new List<string>();
        var connected = LiascapePlayerScreens.Connected;
        foreach (var s in ScreenIdentity.InOrder(ScreensService.Load().Screens))
        {
            if (s.Follow || !s.Use || !connected.ContainsKey(s.Id) || s.Session is not { Paths.Count: > 0 } session) continue;
            // its own rotation restored with the player's snapshot, or something on it, or no answer: nothing to replay
            if (PlayerProgram.For(s.Id).IsActive || LiascapePlayerMedia.ShowsAnything(s.Id) != false && !LiascapePlayerMedia.NotPutOn(s.Id)) continue;
            LiascapePlayerClient.Log($"restore: {s.Name} doesn't show it — replaying its own {(session.Playlist ? "playlist" : "wallpaper")}");
            try
            {
                if (!session.Playlist)
                {
                    var name = Path.GetFileName(session.Paths[0].TrimEnd('/'));
                    var switched = ApplyOnScreen(s.Id, session.Paths[0]);
                    if (switched == null || !switched.Wait(15_000) || switched.Result == null)
                        failed.Add($"liascape-player didn't take {s.Name}'s wallpaper ({name}): {LiascapePlayerClient.Shared.LastError ?? "see liascape-player-adapter.log"}");
                    continue;
                }
                var settings = SettingsService.Load();
                var ps = PlaylistService.LoadState(s.Id)?.Settings;
                var rotation = EffectiveRotation(settings, ps);
                var load = LoadProgram(session.Paths, settings, ps, ps?.Order == PlaylistOrder.Shuffle, rotation.Interval, rotation.Advance, from: null,
                    target: s.Id);
                if (load == null) failed.Add($"{s.Name}'s playlist: {NoPlayableInPlaylist}");
                else if (!load.Wait(15_000)) failed.Add($"liascape-player didn't load {s.Name}'s playlist within 15 s");
                else if (load.Result is string why) failed.Add($"{s.Name}'s playlist didn't load: {why}");
            }
            catch (InvalidOperationException e) { failed.Add($"{s.Name}'s own wallpaper can't play: {e.Message}"); }
        }
        foreach (var f in failed) LiascapePlayerClient.Log($"restore: {f}");
        return failed;
    }

    private static void RestoreAll(AppSettings settings)
    {
        if (LiascapePlayerProgram.IsActive)
        {
            LiascapePlayerClient.Log($"restore: the player's rotation plays ({Path.GetFileName(LiascapePlayerProgram.CurrentPath ?? "")}) — nothing to replay");
            return;
        }
        switch (LiascapePlayerMedia.ShowsAnything())
        {
            case true when !LiascapePlayerMedia.NotPutOn("all"):
                LiascapePlayerClient.Log("restore: the player shows its restored wallpaper — nothing to replay");
                return;
            case null:
                LiascapePlayerClient.Log("restore: the player didn't answer what it shows — not replaying over it");
                return;
        }
        var session = settings.LastSession;
        if (session == null || session.Paths.Count == 0) { LiascapePlayerClient.Log("restore: nothing shown, no last session to replay"); return; }
        LiascapePlayerClient.Log($"restore: the last session isn't on screen — replaying it ({session.Paths.Count} item(s))");
        if (!session.Playlist)
        {
            var switched = Apply(session.Paths[0], keepPause: false)
                ?? throw new InvalidOperationException($"the last wallpaper ({Path.GetFileName(session.Paths[0].TrimEnd('/'))}) can't play");
            if (!switched.Wait(15_000) || switched.Result == null)
                throw new InvalidOperationException($"liascape-player didn't take the switch to the last wallpaper ({Path.GetFileName(session.Paths[0].TrimEnd('/'))}): {LiascapePlayerClient.Shared.LastError ?? "see liascape-player-adapter.log"}");
            return;
        }
        // its order and rotation as the bar and the settings have them now (a live edit since it started changed them there)
        var ps = PlaylistService.LoadCurrentState()?.Settings;
        var rotation = EffectiveRotation(settings, ps);
        var load = LoadProgram(session.Paths, settings, ps, ps?.Order == PlaylistOrder.Shuffle, rotation.Interval, rotation.Advance, from: null)
            ?? throw new InvalidOperationException(NoPlayableInPlaylist);
        // `liascape restore` exits right after: the load's own outcome, never a silent exit 0
        if (!load.Wait(15_000)) throw new InvalidOperationException("liascape-player didn't load the last session's playlist within 15 s");
        if (load.Result is string why) throw new InvalidOperationException($"the last session's playlist didn't load: {why}");
    }

    // Pick a random video and apply it as a single wallpaper. A running rotation picks its own (`program.random`);
    // otherwise a one-shot from the full library.
    //
    // Excludes unplayable items (IsSkippedPath — same contract as StepLibrary) from the pool so a random pick never
    // lands Apply() on a scene that can't play. An empty library is still a silent no-op (nothing to play, not an
    // error); a non-empty library with NO playable item throws so the caller can surface it
    // instead of letting Apply() 500.
    public static void ApplyRandom()
    {
        var pause = PauseOnUserSwitch();
        if (LiascapePlayerProgram.IsActive) { ResumeForRotation(pause); LiascapePlayerProgram.Random(); return; }
        ApplyRandomNow(pause.Keep);
    }

    private static void ApplyRandomNow(bool keepPause)
    {
        var settings = SettingsService.Load();
        if (RandomLibraryPath(settings.LastSession?.Paths.FirstOrDefault(), settings) is not { } pick) return;
        Apply(pick, keepPause);
        SettingsService.Update((s) => s.LastSession = new LastSession { Paths = [pick] });
    }

    // a playable library item other than `other` when there is one; null = an empty library, throws when none can play
    private static string? RandomLibraryPath(string? other, AppSettings settings, string target = "all")
    {
        var library = LibraryService.LoadAll();
        if (library.Count == 0) return null;
        bool scenesOk = ScenesPlayableOn(target, settings);
        var pool = library.Select(i => i.VideoPath).Where(p => !IsSkippedPath(p, scenesOk) && MissingReason(p) == null).ToList();
        if (pool.Count == 0) throw NothingPlayable(library.Select(i => i.VideoPath));
        return AnyOtherThan(pool, other);
    }

    // scenes play on `target` ("all" or a screen's id): they can play at all, and its screens' rule lets them (a screen with
    // scenes off; All while a follower has them off) — what a library step on it passes over. Guard: adapter IT
    // § "screens: per-screen settings live"
    internal static bool ScenesPlayableOn(string target, AppSettings settings) =>
        PlayerStatus.ScenesPlayable(settings)
        && ScreenRules.SceneRefusal(target, true, ScreensService.Load(), LiascapePlayerScreens.ConnectedIds) == null;

    // the player owns the pause: one essential toggle that reads `player.paused` and sets the opposite. `said` gets the new
    // value once the player has it (LiascapePlayerMedia.QueuePauseToggle)
    public static void TogglePause(Action<bool> said)
    {
        lock (_lock) LiascapePlayerMedia.QueuePauseToggle(said);
    }

    // An mpv-style command (`set_property volume 80`): MpvPropertyMap translates it and
    // LiascapePlayerMedia queues it.
    public static void SendCommand(params object[] args) => LiascapePlayerMedia.Mpv(args);

    // Automute-driven mute. Updates _autoMuted always; blocked from sending unmute if user has explicitly muted.
    public static void SetMute(bool mute)
    {
        _autoMuted = mute;
        _isMuted = mute || _userMuted;
        if (!mute && _userMuted) return;
        SendCommand("set_property", "mute", _isMuted);
    }

    // The in-player auto-mute has every source muted: `gain.automute`, the player's own slot — `_autoMuted` and
    // `gain.mute` stay the user's there. Asked of the player, so a one-shot CLI process (the keybind, app closed) knows too.
    public static bool AutoMutedInPlayer => AudioMonitor.AutoMuteInPlayer && LiascapePlayerMedia.AutoMuteActive();

    // The user unmutes an auto-mute (toggle-mute, `POST /mute`): holds until the foreign audio ended, whoever auto-mutes
    // (AudioMonitor's own state stays "muted" until then; the player's `automute.release`).
    public static void UnmuteAuto()
    {
        if (AudioMonitor.AutoMuteInPlayer) LiascapePlayerMedia.ReleaseAutoMute();
        SetMute(false);
    }

    // User-initiated mute (keybind, UI toggle). Always applies; sets _userMuted so automute can't undo it.
    public static void SetUserMute(bool mute)
    {
        _userMuted = mute;
        _isMuted = mute || _autoMuted;
        try
        {
            var path = UserMuteStatePath;
            // still silent for this app's own auto-mute: no word for the player, which keeps what it has
            if (!mute && _autoMuted) { if (File.Exists(path)) File.Delete(path); }
            else AtomicFile.WriteAllText(path, mute ? "true" : "false");
        }
        catch { }
        SendCommand("set_property", "mute", _isMuted);
    }

    // `/volume {value}`: the playing item's volume, now (no persist)
    public static void SetVolume(int volume) => SendCommand("set_property", "volume", (double)volume);

    // The Settings page's global Volume/Speed drag preview (`/preview {global:true}`, no persist — the
    // UI's debounced /settings persists): every live wallpaper WITHOUT its own override for that field
    // takes the dragged value (effective = override ?? global); an overridden one never moves.
    public static void PreviewGlobal(int? volume, double? speed) => LiascapePlayerMedia.PreviewGlobal(volume, speed);

    // A per-wallpaper override changed: the resolver, on the source(s) showing THAT item (may be an in-flight
    // transition's pending B), seamlessly; coalescible — it re-reads the override when it runs. Effective = override ??
    // global, so clearing an override (index key dropped because it == global) snaps the item back to the global value.
    public static void ApplyOverrideLive(string path) => LiascapePlayerMedia.ApplyOverride(path);

    // A scene item's user properties changed (`/library/scene-props`, saved first): its live source(s) get the new
    // `scene_props` (the worker sets each changed one on the running scene — live, same worker); `preview` = a drag's
    // unsaved values (`/library/scene-props/preview`).
    // `place`: a wallpaper set per screen, there alone ("all" or a screen's id). `held`: saved under HoldSceneSound, `name` alone (null = every property).
    public static void ApplyScenePropsLive(string path, IReadOnlyDictionary<string, System.Text.Json.JsonElement>? preview = null, string? place = null, bool held = false, string? name = null)
    {
        if (!IsScenePath(path)) { if (held) LiascapePlayerMedia.DropSceneSound(path); return; }
        if (preview != null) LiascapePlayerMedia.PreviewSceneProps(path, preview, place);
        else LiascapePlayerMedia.ApplySceneProps(path, place, held, name);
    }

    // `/settings` live-apply: ONE resolver pass (LiascapePlayerMedia.ApplyEffective) — every live source gets its own
    // effective volume/speed (override ?? global), af, mute and decode/buffer settings, and the layer its fit, each
    // diffed against what it runs (only what differs is sent; a no-op save sends nothing).
    public static void ApplyEffectiveLive() => LiascapePlayerMedia.ApplyEffective();

    // The volume keybinds, ±delta clamped 0–100, by `VolumeKeyTarget`: "auto" (default) moves the playing
    // wallpaper's own volume when it has one, else the global; "item" always the playing wallpaper's own
    // (override ?? global → its override); "global" always the global — then an overridden wallpaper keeps
    // its own (pushing the new global onto it would snap it back on the next settings save). Live either
    // A wallpaper set per screen: what All shows it at (the keys act on what All plays).
    // way: an override like /library/volume (save + ApplyOverrideLive), the global by the effective value.
    // Returns the item whose override moved (null: the global did, or nothing changed) for the UI event.
    public static string? AdjustVolume(int delta)
    {
        var settings = SettingsService.Load();
        var cur = QueryCurrentPath();
        var own = cur != null ? LibraryService.ReadVolumeOverride(cur) : null;
        if (cur != null && (settings.VolumeKeyTarget == "item" || (settings.VolumeKeyTarget != "global" && own != null)))
        {
            var (from, to) = LibraryService.StepVolumeOverride(cur, delta);
            if (to == from) return null;
            ApplyOverrideLive(cur);
            return cur;
        }
        // the step from what's saved, inside the settings lock: a value computed from the load above lost every
        // concurrent step but one (16 keybinds at once → +5; scripts/test-cross-process.sh)
        int prevVolume = 0;
        var saved = SettingsService.Update(s => { prevVolume = s.Volume; s.Volume = Math.Clamp(s.Volume + delta, 0, 100); });
        if (saved.Volume == prevVolume) return null;
        // the resolver — every live source its own effective volume (an overridden one keeps it)
        LiascapePlayerMedia.ApplyEffective();
        return null;
    }

    // A scene's library path is its item FOLDER (workshop/<id> or local/<id> — a numeric-id dir, no
    // file extension); a video/image path always ends in a media extension. So "no extension" ⟺ scene.
    public static bool IsScenePath(string path) =>
        !string.IsNullOrEmpty(path) && Path.GetExtension(path).Length == 0;

    // Is this item skipped by the pickers (next/prev/random, a rotation's advance)? A scene when scenes
    // can't play, or (D6) when it is marked crashed and not whitelisted — what the sidebar's crash notice
    // promises ("rotations skip it"); a user's own apply still plays it (Apply). Pure — the self-test's truth table.
    public static bool SkipScene(bool isScene, bool playable, bool crashed, bool whitelisted) =>
        isScene && (!playable || (crashed && !whitelisted));

    // A preset that can't play now, and why (Presets.StatusOf, read fresh: its base missing, not a scene); null = not a
    // preset, or one that plays. Never played as its plain base: Apply refuses it with the reason and every picker and
    // the program's `skip` pass it by. Guard: player-selftest SceneSkipAssertions, adapter IT § presets
    public static string? PresetUnplayableReason(string path) =>
        IsScenePath(path) && Presets.Read(path) != null ? Presets.StatusOf(path).Reason : null;

    // Why a library item can't play at all, whatever the player can do: a preset's reason (PresetUnplayableReason), else a
    // Workshop download Steam left unfinished (LibraryService.IsIncompleteWorkshopItem). Null = it may play. Apply, play-from
    // and a playlist of only such items refuse with it; the pickers and a rotation's skip flag pass it by (IsSkippedPath).
    // Guard: scripts/test-item-actions.sh § incomplete
    public static string? UnplayableReason(string path) =>
        PresetUnplayableReason(path) ?? (LibraryService.IsIncompleteWorkshopItem(path) ? LibraryService.IncompleteApplyReason : null);

    // `source.broken` (a scene's worker crashed past its restart budget, 3 in 60 s) → marked crashed in its index entry
    // (rotations skip it unless whitelisted, D6; a click still plays it), the UI told (WS `scene-crashed`), and — by
    // design — a rotation PLAYING it advances at once (the player's program; its skip flag follows the mark). A single
    // wallpaper keeps what the player shows (its last frame or preview, silent).
    // Throws when the mark couldn't be saved, after all of that: it holds for this run (LibraryService.MarkCrashed), and the
    // player's outbox keeps the fact until a drain can store it. `at`: when it broke, for one a drain brings (null = just
    // now); one that changes nothing (already marked, cleared since) is told to nobody again.
    // Guard: player-selftest OutboxDrainAssertions
    public static void OnSceneBroken(string path, DateTimeOffset? at = null)
    {
        if (string.IsNullOrEmpty(path) || !IsScenePath(path)) return;
        bool saved = LibraryService.MarkCrashed(path, at, out bool news);
        if (news)
        {
            if (at != null) LiascapePlayerClient.Log($"scene {System.IO.Path.GetFileName(path)} broke while the backend was away — marked crashed");
            OnSceneCrashed?.Invoke(path);
            AdvanceIfPlaying(path, "scene broken while playing");
        }
        if (!saved) throw new System.IO.IOException($"the crash mark of {System.IO.Path.GetFileName(path)} isn't saved");
    }

    // `scene.vram_exceeded` — the player's VRAM guard stopped this scene's worker (it used more than
    // `player.scene_vram_limit_mib`). For playback exactly like a broken scene — a rotation playing it
    // advances at once, a single wallpaper keeps what the player shows (its last frame) — but it is NOT marked
    // crashed (it isn't broken; with a higher limit or less on the GPU it plays): the UI is told why instead
    // (WS `scene-vram-stopped {path, usedMib, limitMib, message}`).
    public static string VramStoppedMessage(double usedMib, double limitMib) =>
        $"it used {usedMib:0} MiB of video memory, over the {limitMib:0} MiB cap";

    public static void OnSceneVramStopped(string path, double usedMib, double limitMib)
    {
        if (string.IsNullOrEmpty(path) || !IsScenePath(path)) return;
        OnSceneVramStoppedCb?.Invoke(path, usedMib, limitMib, VramStoppedMessage(usedMib, limitMib));
        AdvanceIfPlaying(path, $"scene over the VRAM limit ({usedMib:0} > {limitMib:0} MiB)");
    }

    // why liascape-player can't play a scene here, for reasons that aren't any scene's (a worker couldn't load the scene
    // renderer: LiascapePlayerClient.RendererMissing), else null: the UI greys every scene and preset card with it
    // (store unplayableReasonOf) and pickers and rotations already skip them (the player drops its `scene` capability
    // meanwhile: ScenesPlayable). Never a crash mark, or one broken install would mark every scene it reached. Never
    // waits: the latch as it stands, a fresh word asked off-thread (a change → WS scenes-blocked).
    public static string? ScenesBlockedReason
    {
        get
        {
            var c = LiascapePlayerClient.Shared;
            c.KickSceneWord();
            return c.RendererMissing;
        }
    }

    // liascape-player's low-VRAM hold, in the words the UI shows while it holds (the now-playing line): the wallpapers
    // are paused (in `stop` mode their memory freed too, a still shown; `switch` mode's still once nothing lighter fits)
    // because video memory is low, and how much free memory it waits for; or `switch` mode's lighter item playing in
    // another's place, named by its library title. Guards: probe-matrix vram:held, adapter IT § "the low-VRAM hold is
    // visible".
    public static string VramHoldMessage(Liascape.Player.VramHoldInfo h)
    {
        if (h.StandIn == "switched")
            return h.From is { Length: > 0 } from
                ? $"Switched to a lighter wallpaper: low video memory for {LibraryStore.GetMeta(from)?.Title ?? Path.GetFileName(from.TrimEnd('/'))}"
                : "Switched to a lighter wallpaper: low video memory";
        var lead = h.StandIn == "still" ? "Showing a still" : "Paused";
        return h.FreeMib is double f && h.NeededMib is double n
            ? $"{lead}: low video memory — {f:0} MB free, needs {n:0} MB"
            : $"{lead}: low video memory";
    }

    // the message while the low-VRAM hold holds, else null
    public static string? VramHoldNow =>
        LiascapePlayerClient.Shared.VramHold is { } h ? VramHoldMessage(h) : null;

    // the hold took the wallpapers or let go → the UI (WS `vram-hold {message}`, null once it let go)
    public static void OnVramHold(Liascape.Player.VramHoldInfo? hold) =>
        OnVramHoldCb?.Invoke(hold == null ? null : VramHoldMessage(hold));

    // the latch moved → the UI (WS `scenes-blocked {reason}`) and the program's items (their skip follows ScenesPlayable)
    public static void OnScenesBlocked(string? reason)
    {
        OnScenesBlockedCb?.Invoke(reason);
        LiascapePlayerProgram.PushItems();
    }

    // the playing item of a running rotation, All's or a screen's own, is `path`: the player's program advanced by itself (a
    // broken / VRAM-stopped current item) — its item's skip flag follows the crash mark; anything else (a single wallpaper, a
    // pending B) → nothing. Guard: adapter IT § "screens: a scene that breaks in a screen's own playlist"
    private static void AdvanceIfPlaying(string path, string why)
    {
        if (!PlayerProgram.Known.Any(p => p.IsActive)) return;
        LiascapePlayerClient.Log($"{why}: {System.IO.Path.GetFileName(path)} — the player's program advances");
        LiascapePlayerProgram.PushItem(path);
    }

    // The pickers' rule for a program item's `skip` flag (LiascapePlayerProgram.BuildItems).
    public static bool SkippedForRotation(string path, bool scenesPlayable) => IsSkippedPath(path, scenesPlayable);

    // A program switch committed (`program.current`, its effect started): what every client is told plays. The program
    // measures nothing itself — every unmeasured video of it was kicked when its items were built, so with the app
    // closed only an item never measured before plays raw.
    public static void OnProgramSwitched(string path, string target = "all") { RecentWallpapers.NoteSoon(path); AnnounceWallpaper(path, target); }

    // Load `paths` (the playlist bar's order; the player shuffles) as the player's program. `from`: "start" | "resume" |
    // "index" (+ `index` into `paths`); null = the playlist's effective start mode (a start: Play, a restore). Returns the
    // queued load (its result: null = loaded, else why not), or null when nothing in it can play — then nothing is
    // queued and what plays is left alone; the caller says why (NoPlayableInPlaylist).
    public static Task<string?>? LoadProgram(IReadOnlyList<string> paths, AppSettings s, PlaylistSettings? ps, bool shuffle, int intervalSeconds, bool advance,
        string? from, int index = 0, string? key = null, string target = "all", Action? beforeLoad = null, ScreensFile? screens = null)
    {
        if (paths.Count == 0) return null;
        var spec = LiascapePlayerProgram.BuildSpec(paths, s, ps, shuffle, intervalSeconds, advance, key, target, screens);
        if (spec.Items.All(i => i.Skip))
        {
            LiascapePlayerClient.Log("program: no item of the playlist can play — not loaded");
            return null;
        }
        // the program's items are a set (a path listed twice is one item): the index of the chosen path there, not in
        // `paths`. Guard: scripts/test-liascape-player-adapter.sh § "play-from a path listed twice"
        if (from == "index")
            index = Math.Max(0, index >= 0 && index < paths.Count ? spec.Items.FindIndex(i => i.Path == paths[index]) : 0);
        from ??= EffectiveStart(s, ps) == "resume" ? "resume" : "start";
        beforeLoad?.Invoke(); // it loads: what the caller changes only for a play that happens (the screens' groups)
        return PlayerProgram.For(target).Load(spec, from, index, keepPause: false);
    }

    public const string NoPlayableInPlaylist =
        "Nothing in this playlist can play: scenes need \"Play scenes\" and Wallpaper Engine's assets, a crashed scene plays in a playlist only when whitelisted, and a preset needs its base scene";

    private const string NoPlayableMessage =
        "No playable wallpaper in the library — every item is a scene that can't play: scenes need \"Play scenes\" + Wallpaper Engine's assets (liascape-player), and a crashed scene plays only when whitelisted";

    private static InvalidOperationException NothingPlayable(IEnumerable<string> library) =>
        new(library.All(p => MissingReason(p) != null)
            ? "No wallpaper in the library is there: they were moved or deleted, or the drive they are on isn't connected" : NoPlayableMessage);

    // Same rule for a whole-library scan: resolve ScenesPlayable once (a settings load + the player's capability)
    // instead of once per scene item; the crash mark is one index read per scene.
    internal static bool IsSkippedPath(string path, bool scenesPlayable)
    {
        if (LibraryService.IsIncompleteWorkshopItem(path)) return true;
        if (!IsScenePath(path)) return false;
        if (!scenesPlayable || PresetUnplayableReason(path) != null) return true;
        var m = LibraryStore.GetMeta(path);
        return SkipScene(true, true, (m?.Crashed ?? false) || LibraryService.CrashedKept(path), m?.Whitelist ?? false);
    }

    // A background loudness measurement just landed (LibraryService.EnsureLoudnessAsync; a scene's `scene.loudness`
    // goes through LiascapePlayerMedia.OnSceneLoudness instead — set once per play): with normalization on, the item may be
    // playing right now — unmeasured when it started (or when normalization was switched on), so it ran without
    // `gain.normalize` and nothing applied it once measured (until its next switch): every live source its own item's value.
    public static void OnLoudnessMeasured(string path)
    {
        try { if (SettingsService.Load().NormalizeAudio) LiascapePlayerMedia.ApplyEffective(); else LiascapePlayerMedia.ApplyLoudness(path); }
        catch { }
    }
}
