using System;
using System.Collections.Generic;
using System.IO;
using System.Linq;
using System.Text.Json;
using Liascape.Models;
using Liascape.Player;

namespace Liascape.Helpers;

// GET /health/features (docs/decisions.md § "Report a missing dependency with a warning, never hide the control"):
// every feature that silently degrades when a build piece or a runtime
// tool is missing, with whether it works HERE, why not, and the settings (camelCase AppSettings keys, what the UI's
// rows carry as `rk`) it breaks — the UI puts a warning icon with the reason on each of those rows.
// `ok`: true = works, false = won't work (reason says why + what to install), null = not known (e.g. the GPU interop
// before a player ran). The player's own pieces come from its `hello.health` (docs/player/modules/command-api.md), else from
// `liascape-player health` / `scene-check` in this backend's environment (what a player it starts would see).
public static class FeatureHealth
{
    // `inUse` = the user has the feature switched on / selected now (Report: InUse) — the UI's summary lists only what
    // breaks something in use; the row icons show regardless (so a toggle warns before it's turned on)
    [Liascape.Web.ApiShape] public sealed record Feature(string id, string label, bool? ok, string? reason, string[] affects, bool inUse = true);

    // What one report is built from — gathered by Report(), a table in the self-test.
    public sealed record Inputs(
        string? LiascapePlayerMissing,       // null = the binary resolves, else why not
        JsonElement? PlayerHealth,     // hello.health / `liascape-player health` (null: no answer)
        (bool ok, string? reason) Scenes,
        Func<string, bool> OnPath,
        bool SessionBus = true,        // a D-Bus session bus is reachable (the Signal's MPRIS check reads it)
        Autostart.Status? Autostart = null, // "Start with your desktop": whether its entry runs here (null: not reported)
        string? TrayMissing = null,    // null = liascape-tray resolves, else why not
        IReadOnlyList<(string Source, string Key, string Field)>? IndexUnread = null, // library index entries skipped (LibraryStore.UnreadEntries)
        IReadOnlyList<string>? IndexNotJson = null,   // sources whose index.json isn't JSON (LibraryStore.NotJsonIndexes)
        IReadOnlyList<string>? IndexSetAside = null,  // index files set aside, "<source>/index.json.bad-…" (LibraryStore.SetAsideIndexes)
        IReadOnlyList<string>? IndexUnreadable = null, // sources whose index.json can't be read at all (LibraryStore.UnreadableIndexes)
        string? SettingsDamaged = null,  // a settings file that can't be read, or was set aside (SettingsService.DamageReason)
        string? PlaylistsDamaged = null, // the same for the playlist bars and the saved playlists (PlaylistService.DamageReason)
        string? ScreensDamaged = null,   // and for the screens (ScreensService.DamageReason)
        string? UnsubDamaged = null);    // and for the unsubscribe queue (WorkshopUnsubQueue.DamageReason)

    public static List<Feature> Report(AppSettings s)
    {
        // a missing binary is the first feature
        string? missing = PlayerStatus.ResolveBinary() == null ? PlayerStatus.UnavailableReason : null;
        JsonElement? ph = null;
        (bool, string?) scenes;
        if (missing == null)
        {
            // a probe that throws reads as unknown (the endpoint never 500s over one)
            try { ph = LiascapePlayerClient.Shared.Health().Health; } catch (Exception e) { LiascapePlayerClient.Log($"/health/features: player health: {e.Message}"); }
            // the running player's own word (its reason names what IT couldn't resolve), else the scene rule here
            if (Part(ph, "scenes") is (bool pok, var pwhy)) scenes = (pok, pwhy);
            else
                try { var (ok, why, _) = LiascapePlayerClient.Shared.SceneStatus(withAssets: false); scenes = (ok, why); }
                catch (Exception e) { scenes = (false, $"couldn't check scene support: {e.Message}"); }
        }
        else scenes = (false, missing);
        Autostart.Status? auto = null;
        try { auto = Autostart.Check(s); } catch (Exception e) { Console.WriteLine($"/health/features: autostart: {e.Message}"); }
        string? trayMissing = TrayHelper.ResolveBinary() == null ? TrayHelper.MissingReason : null;
        return Build(new Inputs(missing, ph, scenes, OnPath, SessionBusReachable(), auto, trayMissing,
                LibraryStore.UnreadEntries(), LibraryStore.NotJsonIndexes(), LibraryStore.SetAsideIndexes(),
                LibraryStore.UnreadableIndexes(), SettingsService.DamageReason(),
                PlaylistService.DamageReason(), ScreensService.DamageReason(), WorkshopUnsubQueue.DamageReason()))
            .Select(f => f with { inUse = InUse(f.id, s) }).ToList();
    }

    public static bool InUse(string id, AppSettings s) => id switch
    {
        "liascape-player" => true,
        "scenes" => s.AllowScenes,
        "transitions" => s.GlobalTransitionEnabled,
        "vram" => s.LimitVramPerScene || !string.Equals(s.VramLowMode, "off", StringComparison.OrdinalIgnoreCase),
        "cover" => !string.Equals(AppSettings.CoverMode(s.PauseWhenCovered), "off", StringComparison.Ordinal),
        "hwdec-interop" => !string.Equals(s.HwDec, "no", StringComparison.OrdinalIgnoreCase),
        "auto-mute" => s.AutoMute,
        "mpris" => s.AutoMute && s.AutoMuteOnlyIfMprisActive,
        "autostart" => s.StartWithDesktop,
        "tray" => s.ShowTrayIcon,
        _ => true, // ffmpeg: imports, thumbnails, durations — always
    };

    // what zbus (the player's `lia-mpris`) connects to: DBUS_SESSION_BUS_ADDRESS, else $XDG_RUNTIME_DIR/bus. A `unix:path=`
    // address is checked for its socket; any other form is taken as reachable.
    public static bool SessionBusReachable()
    {
        var a = Environment.GetEnvironmentVariable("DBUS_SESSION_BUS_ADDRESS");
        if (string.IsNullOrEmpty(a))
            return Environment.GetEnvironmentVariable("XDG_RUNTIME_DIR") is { Length: > 0 } run && File.Exists(Path.Combine(run, "bus"));
        foreach (var part in a.Split(';'))
        {
            if (!part.StartsWith("unix:")) return true;
            var path = part["unix:".Length..].Split(',').Select(kv => kv.Split('=', 2)).FirstOrDefault(kv => kv.Length == 2 && kv[0] == "path")?[1];
            if (path == null || File.Exists(path)) return true; // abstract / dir= forms: not checked
        }
        return false;
    }

    public static bool OnPath(string tool) =>
        (Environment.GetEnvironmentVariable("PATH") ?? "").Split(':')
            .Any(d => d.Length > 0 && File.Exists(Path.Combine(d, tool)));

    // {ok, reason} of one `hello.health` entry; a missing entry / no answer = unknown
    private static (bool? ok, string? reason) Part(JsonElement? h, string name)
    {
        if (h is not { ValueKind: JsonValueKind.Object } o || !o.TryGetProperty(name, out var e) || e.ValueKind != JsonValueKind.Object) return (null, null);
        bool? ok = e.TryGetProperty("ok", out var okEl) ? okEl.ValueKind switch { JsonValueKind.True => true, JsonValueKind.False => false, _ => null } : null;
        string? reason = e.TryGetProperty("reason", out var r) && r.ValueKind == JsonValueKind.String ? r.GetString() : null;
        return (ok, reason);
    }

    public static List<Feature> Build(Inputs i)
    {
        var f = new List<Feature>
        {
            new("liascape-player", "liascape-player (the wallpaper player)", i.LiascapePlayerMissing == null, i.LiascapePlayerMissing, []),
            new("scenes", "Wallpaper Engine scenes", i.Scenes.ok,
                i.Scenes.ok ? null : i.Scenes.reason ?? "scenes can't play here", ["allowScenes"]),
        };
        bool onPlayer = i.LiascapePlayerMissing == null;
        if (onPlayer)
        {
            var (eok, ewhy) = Part(i.PlayerHealth, "effects");
            f.Add(new("transitions", "Transition effects", eok, eok == false ? ewhy : null,
                ["globalTransitionEnabled", "transitionMethod", "transitions"]));
            var (vok, vwhy) = Part(i.PlayerHealth, "vram");
            f.Add(new("vram", "VRAM measurement", vok, vok == false ? vwhy : null,
                ["limitVramPerScene", "sceneVramLimitMib", "sceneVramStopShows", "vramLowMode"]));
            var (hok, hwhy) = Part(i.PlayerHealth, "hwdec_interop");
            f.Add(new("hwdec-interop", "Zero-copy hardware decoding", hok, hok == false ? hwhy : null, ["hwDec"]));
            // the cover Signal's window-state source (Hyprland / Sway IPC, wlr-foreign-toplevel): none → "Pause behind windows" can't act
            var (cok, cwhy) = Part(i.PlayerHealth, "cover");
            f.Add(new("cover", "Pause behind windows", cok, cok == false ? cwhy : null, ["pauseWhenCovered"]));
            // the player's own PipeWire audio bus (docs/player/modules/audio-bus.md): down → the sources play on mpv's default
            // device (nothing stops, but no bus meter and no in-player auto-mute). No setting of its own to mark: it
            // shows in the Settings summary only. Unknown while the first session is being set up / before a player ran.
            var (bok, bwhy) = Part(i.PlayerHealth, "bus");
            f.Add(new("audio-bus", "Player audio bus (PipeWire)", bok, bok == false ? bwhy : null, []));
            // the player's PipeWire graph threads and every scene's sound run real-time (hello.health.realtime): off = rtkit refused
            // one (a request burst at login, a playlist's switches), so its audio can drop out while the CPU is busy; the player
            // keeps asking and the entry goes once it is granted. Like the bus, no setting row: the Settings summary only.
            var (rok, rwhy) = Part(i.PlayerHealth, "realtime");
            f.Add(new("realtime", "Real-time audio scheduling", rok, rok == false ? rwhy : null, []));
        }
        // auto-mute: the player's `automute` Signal hears other apps' audio itself — no pactl / parec / playerctl; "Only
        // mute for media players" needs a session bus. Its health part `automute` false (LIASCAPE_PLAYER_AUTOMUTE=0, its
        // audio bus down): the backend's AudioMonitor mutes while the app is open, nothing with it closed — said so, with
        // AudioMonitor's tools (pactl + parec, playerctl). Unknown (no player ran yet, the gate on): unknown.
        var (amok, amwhy) = onPlayer ? Part(i.PlayerHealth, "automute") : (false, null);
        if (onPlayer && amok != false)
        {
            f.Add(new("auto-mute", "Auto-mute", amok, null, ["autoMute"]));
            bool? mok = amok == true ? i.SessionBus : null;
            f.Add(new("mpris", "MPRIS check (auto-mute)", mok,
                mok == false ? "no D-Bus session bus — \"Only mute for media players\" can't see any player, so auto-mute never mutes with it on" : null,
                ["autoMuteOnlyIfMprisActive"]));
        }
        else
        {
            var am = new[] { "pactl", "parec" }.Where(t => !i.OnPath(t)).ToArray();
            string? why = am.Length == 0 ? null
                : $"{string.Join(" and ", am)} not found in PATH (libpulse / pipewire-pulse tools) — auto-mute can't hear other apps' audio";
            if (onPlayer) // the player has no in-player auto-mute: AudioMonitor, with the app open only
                why = $"{amwhy ?? "the player has no in-player auto-mute"}: auto-mute works only while the app is open"
                    + (why != null ? $", and {why}" : "");
            f.Add(new("auto-mute", "Auto-mute", why == null, why, ["autoMute"]));
            bool pc = i.OnPath("playerctl");
            f.Add(new("mpris", "MPRIS check (auto-mute)", pc, pc ? null : "playerctl not found in PATH — \"Only mute for media players\" can't see any player, so auto-mute never mutes with it on",
                ["autoMuteOnlyIfMprisActive"]));
        }
        var ff = new[] { "ffmpeg", "ffprobe" }.Where(t => !i.OnPath(t)).ToArray();
        f.Add(new("ffmpeg", "ffmpeg", ff.Length == 0,
            ff.Length == 0 ? null : $"{string.Join(" and ", ff)} not found in PATH — loudness can't be measured (\"Audio normalization\"), and imports, thumbnails, video previews and video durations fail",
            ["normalizeAudio", "previewNotHovered"]));
        // "Start with your desktop": its entry runs only where something runs autostart entries (Autostart.Detect); a
        // compositor config that already runs restore needs none; unknown stays unknown
        if (i.Autostart is { } a)
        {
            bool? ok = a.state == "compositor" ? true : a.missing != null ? false
                : a.state switch { "runs" => true, "wontRun" => false, _ => null };
            string? why = ok != false ? null : a.missing ?? $"{a.reason}, so its autostart entry never runs. Add \"{a.line}\" to its config instead";
            f.Add(new("autostart", "Start with your desktop", ok, why, ["startWithDesktop"]));
        }
        // "Show a tray icon": its helper liascape-tray (TrayHelper) — a build or install without it showed no icon and
        // said so only in the backend's log. Guard: probe-health "missing: tray"
        f.Add(new("tray", "Tray icon", i.TrayMissing == null, i.TrayMissing, ["showTrayIcon"]));
        // a library index entry this build can't read (LibraryStore.ReadIndex): its item shows without its saved details
        // (title, overrides, tags) and the entry is kept as it is. No setting of its own: the Settings summary only.
        // An index file that isn't JSON: its items show bare until a write sets it aside whole (index.json.bad-<time>), which
        // stays named until the user deletes it or puts it back fixed. An index file that can't be read at all (a read error,
        // no permission): every write to it is refused until it can. Guard: scripts/test-library-facts.sh § 8, § 9, § 10
        var unread = i.IndexUnread ?? [];
        var notJson = i.IndexNotJson ?? [];
        var aside = i.IndexSetAside ?? [];
        var unreadable = i.IndexUnreadable ?? [];
        var iwhy = new List<string>();
        if (unread.Count > 0)
            iwhy.Add($"{(unread.Count == 1 ? "1 library entry" : $"{unread.Count} library entries")} this version can't read: "
              + string.Join(", ", unread.Take(5).Select(u => $"{u.Source}/{u.Key} (its \"{u.Field}\")"))
              + (unread.Count > 5 ? $" and {unread.Count - 5} more" : "")
              + ". Those items show without their saved details; the entries stay in the library's index.json as they are");
        if (notJson.Count > 0)
            iwhy.Add($"{string.Join(", ", notJson.Select(s => $"{s}/index.json"))} isn't JSON: its items show without their saved "
              + "details, and the next change sets the file aside");
        if (aside.Count > 0)
            iwhy.Add($"an index that wasn't JSON was set aside as {string.Join(", ", aside)} and a fresh one started: fix it and "
              + "put it back as index.json (with Liascape closed) to get its saved details back, or delete it");
        if (unreadable.Count > 0)
            iwhy.Add($"{string.Join(", ", unreadable.Select(s => $"{s}/index.json"))} can't be read: its items show without their saved "
              + "details, and no change to them is saved until the file can be read again");
        f.Add(new("library-index", "Library index", iwhy.Count == 0, iwhy.Count == 0 ? null : string.Join(". ", iwhy), []));
        // the settings, a playlist or the screens started afresh: said while there is something to put back, no entry otherwise.
        // Guard: scripts/test-cross-process.sh § damaged settings, § damaged bars, § damaged screens, § a damaged queue
        if (i.SettingsDamaged is { } damaged) f.Add(new("settings-file", "Settings file", false, damaged, []));
        if (i.PlaylistsDamaged is { } playlists) f.Add(new("playlist-files", "Playlist files", false, playlists, []));
        if (i.ScreensDamaged is { } screens) f.Add(new("screens-file", "Screens file", false, screens, []));
        if (i.UnsubDamaged is { } unsub) f.Add(new("unsubscribe-queue", "Unsubscribe queue", false, unsub, []));
        return f;
    }
}
