using System;
using System.Collections.Generic;
using System.IO;
using System.Linq;
using System.Text.Json;
using Liascape.Models;
using Liascape.Player;

namespace Liascape.Helpers;

// Per-source, per-item-folder library. Layout (see LibraryStore):
//   <source>/<key>/<key>.<videoext>|png (+ <key>.jpg/.gif)  web/imported video — folder named after the item; an
//       imported one keeps its source's extension, .gif included (then <key>.gif is the media AND its animated preview)
//   workshop/<id>/{file.mp4, preview.*, project.json}      direct-DL video (owned, Steam-mirror)
//   local/<id> -> symlink into the user's WE dir           subscribed/WE-local video
//   workshop/<id> | local/<id>                             SCENE — the item FOLDER itself is the play path.
//       PlayerHelper.IsScenePath = "no media extension".
//       Scene-ness comes from index .IsScene / project.json type / scene.pkg / a preset (Presets.Read: plays its base).
//   <source>/index.json                                    metadata (volume/speed/crashed/whitelist/source/…)
// Metadata + dedup live in the per-source index.json (see LibraryStore).
public static class LibraryService
{
    private static readonly string[] VideoExts = { ".mp4", ".webm", ".mov", ".mkv", ".avi" };
    private static bool IsVideoFile(string p) => VideoExts.Contains(Path.GetExtension(p).ToLowerInvariant());
    // An imported item keeps its source's own extension (Helpers/ImportService.cs): a video container or an animated gif,
    // which the player plays as a video. Only these: the library finds an imported item's media by `<key>.<ext>`, so an
    // extension it doesn't look for would hide the item. Guard: scripts/test-item-actions.sh § import.
    public static readonly string[] ImportedMediaExts = [.. VideoExts, ".gif"];

    // A still wallpaper's file in a web or imported item folder: `<key>.still<its own extension>`, its bytes as they came (a
    // JPEG stays a JPEG), named apart from the card's `<key>.jpg` thumbnail, which a `<key>.jpg` still would be taken for.
    // A `<key>.png` still is found too (ResolveItemMedia).
    // Guard: scripts/test-item-actions.sh § import "import ij.jpg → stored as ij.still.jpg", scraper-selftest "download: a still …"
    public static string StillName(string key, string ext) => key + ".still" + ext.ToLowerInvariant();
    public static readonly string[] StillExts = [".png", ".jpg", ".jpeg", ".webp"];

    // ---------- read overrides / flags (now from the source index) ----------
    // on what All shows: the volume keys' and the tray's
    public static int? ReadVolumeOverride(string mediaPath) => LibraryStore.GetMeta(mediaPath)?.At("all").Volume;
    public static double? ReadSpeedOverride(string mediaPath) => LibraryStore.GetMeta(mediaPath)?.At("all").Speed;
    public static bool IsWhitelisted(string mediaPath) => LibraryStore.GetMeta(mediaPath)?.Whitelist ?? false;
    public static bool HasCrashed(string mediaPath) => (LibraryStore.GetMeta(mediaPath)?.Crashed ?? false) || CrashedKept(mediaPath);

    // A crash mark the index doesn't have: of an item whose entry is kept as it is (LibraryStore.ReadIndex: SetMeta can't
    // write one there), or one whose save failed, until a save works. It lives here for this run, and every reader of the
    // mark asks it too (HasCrashed, PlayerHelper.IsSkippedPath, the item's hasCrashed); without it a rotation plays the
    // scene again after every crash. Guard: player-selftest KeptEntryCrashAssertions, OutboxDrainAssertions
    private static readonly HashSet<string> _crashedKept = new(StringComparer.Ordinal);
    // when the user lifted a mark in this run (unix ms), for one whose Clear the index can't keep (LibMeta.CrashClearedAt);
    // under _crashedKept's lock
    private static readonly Dictionary<string, long> _crashClearedKept = new(StringComparer.Ordinal);
    private static string? KeptKey(string mediaPath) => LibraryStore.Locate(mediaPath) is { } loc ? loc.Source + "/" + loc.Key : null;
    public static bool CrashedKept(string mediaPath)
    {
        if (KeptKey(mediaPath) is not { } k) return false;
        lock (_crashedKept) return _crashedKept.Contains(k);
    }
    private static bool ForgetCrashedKept(string mediaPath)
    {
        if (KeptKey(mediaPath) is not { } k) return false;
        lock (_crashedKept) return _crashedKept.Remove(k);
    }

    // ---------- write overrides / flags (drop volume/speed when == global → "use global") ----------
    // false: the item's index couldn't be read or written and nothing was saved (LibraryStore.SetMeta); the route answers 409
    // `place` ("all" or a screen's id): what it has there alone, dropped when it equals what it would have there anyway. null =
    // every screen: a wallpaper set per screen loses its values for this one everywhere.
    public static bool SaveVolumeOverride(string mediaPath, int? volume, string? place = null)
    {
        int global = SettingsService.Load().Volume;
        if (place != null)
        {
            int? screen = ScreenOf(place)?.Volume;
            return InPlace(mediaPath, place, (m, v) => v.Volume = volume == (m.Volume ?? screen ?? global) ? null : volume);
        }
        if (volume == global) volume = null;
        return LibraryStore.SetMeta(mediaPath, m => { m.Volume = volume; Everywhere(m, v => v.Volume = null); });
    }

    // ---------- set per screen (LibMeta.Screens) ----------
    private static ScreenSetup? ScreenOf(string place) => place == "all" ? null : ScreensService.Load().Screens.FirstOrDefault(s => s.Id == place && !s.Follow);

    // Why `place` can't have values of its own on this wallpaper, else null
    public static string? PlaceRefusal(string mediaPath, string? place) =>
        place == null ? null
        : LibraryStore.GetMeta(mediaPath) is { Screens: null } ? "This wallpaper's settings are the same on every screen"
        : place != "all" && ScreensService.Load().Screens.All(s => s.Id != place) ? Web.ScreenOps.NoSuchScreen : null;

    // What a wallpaper set per screen has on `place`; one that isn't stays as it is. Values of a screen the screens file
    // doesn't know any more go with the save.
    private static bool InPlace(string mediaPath, string place, Action<LibMeta, PlaceValues> mutate)
    {
        var known = ScreensService.Load().Screens.Select(s => s.Id).ToHashSet(StringComparer.Ordinal);
        return LibraryStore.SetMeta(mediaPath, m =>
        {
            if (m.Screens == null) return;
            if (known.Count > 0) foreach (var gone in m.Screens.Keys.Where(k => k != "all" && !known.Contains(k)).ToList()) m.Screens.Remove(gone);
            if (!m.Screens.TryGetValue(place, out var v)) m.Screens[place] = v = new PlaceValues();
            mutate(m, v);
            if (!v.Any) m.Screens.Remove(place);
        });
    }

    private static void Everywhere(LibMeta m, Action<PlaceValues> mutate)
    {
        foreach (var (place, v) in m.Screens?.ToList() ?? [])
        {
            mutate(v);
            if (!v.Any) m.Screens!.Remove(place);
        }
    }

    // A wallpaper's own values as they were before "Same everywhere" (its Undo)
    public sealed record ScreenChoice(int? Volume, double? Speed, Dictionary<string, JsonElement>? SceneProps, string? SceneLoudnessFp,
        Dictionary<string, PlaceValues> Screens);

    // The sidebar's choice. On: every place starts at what the wallpaper has, so nothing changes. Off: All's values stay (each
    // one All doesn't have: the wallpaper's own), the others go. `lost`: what it was, when a value the user set went.
    // false: the index couldn't be read, nothing saved.
    public static bool SetPerScreen(string mediaPath, bool on, out ScreenChoice? lost)
    {
        ScreenChoice? was = null;
        var props = PlayerHelper.IsScenePath(mediaPath) ? SceneProperties.ForItem(mediaPath) : [];
        bool ok = LibraryStore.SetMeta(mediaPath, m => was = ChooseScreens(m, on, props));
        lost = ok ? was : null;
        return ok;
    }

    // Pure. Guard: player-selftest ItemPlaceAssertions
    internal static ScreenChoice? ChooseScreens(LibMeta m, bool on, IReadOnlyList<SceneProp> props)
    {
        if (on) { m.Screens ??= []; return null; }
        if (m.Screens is not { } screens) return null;
        var was = new ScreenChoice(m.Volume, m.Speed, m.SceneProps, m.SceneLoudnessFp, screens);
        var all = m.At("all");
        bool lost = screens.Any(s => s.Key != "all" && s.Value.Any) || (m.Volume != null && m.Volume != all.Volume) || (m.Speed != null && m.Speed != all.Speed)
            || (m.SceneProps?.Any(p => !JsonElement.DeepEquals(p.Value, all.SceneProps![p.Key])) ?? false);
        m.Screens = null;
        (m.Volume, m.Speed, m.SceneProps) = (all.Volume, all.Speed, all.SceneProps == null ? null : new(all.SceneProps));
        // a value All had only to differ from the wallpaper's own may be the scene's default: not a value of its own any more
        foreach (var p in props)
            if (m.SceneProps?.TryGetValue(p.Name, out var v) == true && SceneProperties.Coerce(p, v) is ({ } c, null) && SceneProperties.SameValue(p, c, p.Default))
                m.SceneProps.Remove(p.Name);
        if (m.SceneProps?.Count == 0) m.SceneProps = null;
        if (all.SceneLoudnessFp != m.SceneLoudnessFp && all.SceneLoudnessFp is { } fp) TakeSceneConfiguration(m, fp);
        return lost ? was : null;
    }

    // false: the index couldn't be read
    public static bool RestorePerScreen(string mediaPath, ScreenChoice was) => LibraryStore.SetMeta(mediaPath, m =>
    {
        (m.Volume, m.Speed, m.SceneProps, m.Screens) = (was.Volume, was.Speed, was.SceneProps, was.Screens);
        if (was.SceneLoudnessFp != null && was.SceneLoudnessFp != m.SceneLoudnessFp) TakeSceneConfiguration(m, was.SceneLoudnessFp);
    });

    // `fp` as this entry's current audio configuration, at exactly its loudness
    internal static void TakeSceneConfiguration(LibMeta m, string fp) { m.SceneLoudnessFp = fp; ApplySceneLoudness(m, jump: true); }

    // A volume key on the item's own volume: the step from what's SAVED, inside the index lock (a value computed from an
    // earlier read lost every concurrent step but one). Its own volume, else the global; dropped when it lands on the
    // global. Returns (from, to); from == to = at the clamp, nothing saved.
    public static (int From, int To) StepVolumeOverride(string mediaPath, int delta)
    {
        int global = SettingsService.Load().Volume, from = global, to = global;
        LibraryStore.SetMeta(mediaPath, m =>
        {
            // set per screen: All's, whose wallpaper the keys act on
            var here = m.Screens?.GetValueOrDefault("all");
            from = here?.Volume ?? m.Volume ?? global;
            to = Math.Clamp(from + delta, 0, 100);
            if (to == from) return;
            if (m.Screens == null) { m.Volume = to == global ? null : to; return; }
            if (here == null) m.Screens["all"] = here = new PlaceValues();
            here.Volume = to == (m.Volume ?? global) ? null : to;
            if (!here.Any) m.Screens.Remove("all");
        });
        return (from, to);
    }

    public static bool SaveSpeedOverride(string mediaPath, double? speed, string? place = null)
    {
        double global = SettingsService.Load().Speed;
        bool Is(double at) => speed is double x && Math.Abs(x - at) < 1e-6;
        if (place != null)
        {
            double? screen = ScreenOf(place)?.Speed;
            return InPlace(mediaPath, place, (m, v) => v.Speed = Is(m.Speed ?? screen ?? global) ? null : speed);
        }
        if (Is(global)) speed = null;
        return LibraryStore.SetMeta(mediaPath, m => { m.Speed = speed; Everywhere(m, v => v.Speed = null); });
    }

    // ---------- scene user properties (SceneProperties; .claude/rules/backend/library.md § Scene properties) ----------
    // One property's override (`value` null = back to the scene's default), or every one (`name` null). A value
    // equal to the default drops the override. Field-level, inside the index lock. `place`: as SaveVolumeOverride's, the
    // values it goes back to there being the wallpaper's own, else the scene's. Returns an error or null.
    public static string? SaveSceneProp(string scenePath, string? name, JsonElement? value, string? place = null)
    {
        const string unread = "Not saved: the library's index file for this item can't be read";
        if (name == null)
            return (place != null ? InPlace(scenePath, place, (_, v) => v.SceneProps = null)
                : LibraryStore.SetMeta(scenePath, m => { m.SceneProps = null; Everywhere(m, v => v.SceneProps = null); })) ? null : unread;
        var p = SceneProperties.Find(scenePath, name);
        if (p == null) return $"{name}: no such property in this scene's project.json";
        System.Text.Json.Nodes.JsonNode? v = null;
        if (value is JsonElement e)
        {
            var (c, err) = SceneProperties.Coerce(p, e);
            if (err != null) return err;
            v = c;
        }
        else if (!p.Editable) return $"{name}: can't be set";
        Dictionary<string, JsonElement>? With(Dictionary<string, JsonElement>? d, bool drop)
        {
            d ??= new Dictionary<string, JsonElement>();
            if (drop) d.Remove(name);
            else d[name] = JsonSerializer.SerializeToElement(v);
            return d.Count == 0 ? null : d;
        }
        bool isDefault = v == null || SceneProperties.SameValue(p, v, p.Default);
        bool saved;
        if (place != null)
            saved = InPlace(scenePath, place, (m, here) =>
            {
                // the scene's default is a value of its own there while the wallpaper's is another
                bool same = m.SceneProps?.TryGetValue(name, out var own) == true && SceneProperties.Coerce(p, own) is ({ } o, null)
                    ? v != null && SceneProperties.SameValue(p, v, o) : isDefault;
                here.SceneProps = With(here.SceneProps, v == null || same);
            });
        else saved = LibraryStore.SetMeta(scenePath, m =>
        {
            m.SceneProps = With(m.SceneProps, isDefault);
            Everywhere(m, here => { here.SceneProps?.Remove(name); if (here.SceneProps?.Count == 0) here.SceneProps = null; });
        });
        return saved ? null : unread;
    }

    // false: not saved, the index can't be read
    public static bool SetWhitelisted(string mediaPath, bool whitelisted) =>
        LibraryStore.SetMeta(mediaPath, m => m.Whitelist = whitelisted);

    // false: the mark isn't saved (the index couldn't be read or written, or the library is away); it holds for this run.
    // `at`: when the scene broke, for a break read again from the player's outbox; null = just now. One from before the
    // user's Clear, or before the item was made, marks nothing. `news`: the scene wasn't marked yet (always, for one just
    // now). A break read again while the index can't be read isn't held: whether the user cleared it since is in there.
    // Guard: player-selftest OutboxDrainAssertions
    public static bool MarkCrashed(string mediaPath, DateTimeOffset? at, out bool news)
    {
        news = at == null;
        if (KeptKey(mediaPath) is not { } k) return true; // outside the library: no entry to keep a mark in
        long? ms = at?.ToUnixTimeMilliseconds();
        bool held;
        lock (_crashedKept)
        {
            if (_crashClearedKept.TryGetValue(k, out var cleared) && ms <= cleared) return true;
            held = _crashedKept.Contains(k);
        }
        if (LibraryStore.IsKeptEntry(mediaPath))
        {
            if (at is { } then && (!LibraryStore.Holds(mediaPath) || LibraryStore.MadeAfter(mediaPath, null, then))) return true;
            lock (_crashedKept) news = _crashedKept.Add(k) || at == null;
            return true;
        }
        bool marks = false, inIndex = false;
        LibraryStore.SetMeta(mediaPath, m =>
        {
            // compared under the index's lock: a Clear can't come between, and an index that can't be read never gets here
            if (at is { } then && (ms <= m.CrashClearedAt || !LibraryStore.Holds(mediaPath) || LibraryStore.MadeAfter(mediaPath, m, then))) return false;
            inIndex = true;
            if (m.Crashed) return false;
            return marks = m.Crashed = true;
        }, out bool lost);
        lock (_crashedKept)
        {
            if (lost && (marks || at == null)) _crashedKept.Add(k);
            else if (!lost && inIndex) _crashedKept.Remove(k); // the index has it now
        }
        news = at == null || (marks && !held);
        return !lost;
    }

    // The sidebar's "Clear" on a crashed scene: playable again (every gate reads the index fresh — Apply, the pickers,
    // the program's skip flag); a new crash marks it again (OnSceneBroken). Field-level, and only an entry that carries the
    // mark (or whose mark is held for this run) is written: a stale request never creates an entry or rewrites the file.
    // Returns whether it cleared one.
    public static bool ClearCrashed(string mediaPath)
    {
        if (LibraryStore.Locate(mediaPath) is not { } loc) return false;
        long now = DateTimeOffset.UtcNow.ToUnixTimeMilliseconds();
        bool held = ForgetCrashedKept(mediaPath), cleared = held;
        if (held) lock (_crashedKept) _crashClearedKept[loc.Source + "/" + loc.Key] = now;
        LibraryStore.UpdateIndex(loc.Source, idx =>
        {
            if (!idx.TryGetValue(loc.Key, out var m) || !(m.Crashed || held)) return false;
            m.Crashed = false;
            m.CrashClearedAt = now;
            return cleared = true;
        });
        return cleared;
    }

    // A scene's font stand-ins from its last load (the player's `scene.fonts`) into its entry: an empty list clears them.
    // Returns whether the entry changed (only then is the file written).
    public static bool MergeFontStandIns(LibMeta m, IReadOnlyList<FontStandIn> list)
    {
        var want = list.Count == 0 ? null : list.Select(s => new FontStandIn { Font = s.Font, Shown = s.Shown }).ToList();
        static string Key(List<FontStandIn>? l) => l == null ? "" : string.Join("\n", l.Select(s => s.Font + "\t" + s.Shown));
        if (Key(m.FontStandIns) == Key(want)) return false;
        m.FontStandIns = want;
        return true;
    }

    // MergeFontStandIns on the item's entry (created only when there is something to keep); false = nothing changed or a
    // path the library doesn't hold.
    public static bool StoreFontStandIns(string mediaPath, IReadOnlyList<FontStandIn> list)
    {
        if (LibraryStore.Locate(mediaPath) is not { } loc) return false;
        bool changed = false;
        LibraryStore.UpdateIndex(loc.Source, idx =>
        {
            if (!idx.TryGetValue(loc.Key, out var m))
            {
                if (list.Count == 0 || !Directory.Exists(Path.Combine(LibraryStore.SourceDir(loc.Source), loc.Key))) return false;
                m = new LibMeta(); idx[loc.Key] = m;
            }
            return changed = MergeFontStandIns(m, list);
        });
        return changed;
    }

    // ---------- loudness (EBU R128) measurement, cached in the index ----------
    public readonly record struct Loudness(double I, double TP, double LRA, double Thresh);

    // Cached measurement for an item, or null if not yet analyzed.
    public static Loudness? ReadLoudness(string mediaPath)
    {
        return LoudnessOf(LibraryStore.GetMeta(mediaPath));
    }
    public static Loudness? LoudnessOf(LibMeta? m) =>
        m?.LoudnessI is { } i && m.LoudnessTP is { } tp && m.LoudnessLRA is { } lra && m.LoudnessThresh is { } th ? new Loudness(i, tp, lra, th) : null;

    // The audio-filter string that gain-matches a measured item to targetLufs: ONE fixed gain for the whole play, the way
    // Spotify normalizes (docs/decisions.md § "Normalize video loudness with one fixed gain capped by the true peak"):
    // turned down as far as needed, turned UP only as far as the item's
    // true peak allows with 1 dB of headroom (PeakCeilingDb) — the sound itself is never altered, no limiter, no rider.
    // Null if the item isn't measured yet. The player's `af` for the item (LiascapePlayerMedia).
    // NOT ffmpeg's loudnorm (audibly fades in, climbs louder toward the end and clicks at the end):
    // even with `linear=true` and the pass-1 measurements it silently falls back to its DYNAMIC mode whenever the linear
    // gain would put the true peak over its TP or the measured LRA is over its target LRA — a 3 s look-ahead rider that
    // makes 3019725456 start +3 dB hot and climb to +4.4 dB over its last 4 s (rendered + measured offline).
    // 62 of 189 measured videos take that path. A quiet item with big peaks plays a little under the
    // target instead (49 of 189; most 1–3 dB) — Spotify's own trade-off (its example: −20 LUFS with −5 dBTP peaks is
    // lifted to −16, not −14). The rejected alternative: the full gain + a peak limiter (Spotify's "Loud" mode) — it
    // audibly flattened the hits on the worst items (up to 14 dB of limiting).
    public static string? LoudnormAf(string mediaPath, double targetLufs)
    {
        return ReadLoudness(mediaPath) is { } m && double.IsFinite(m.I) ? LoudnormAf(m, targetLufs) : null;
    }
    public static string LoudnormAf(Loudness m, double targetLufs)
    {
        return "lavfi=[volume=" + LoudnormGainDb(m, targetLufs).ToString(System.Globalization.CultureInfo.InvariantCulture) + "dB]";
    }
    public static double LoudnormGainDb(Loudness m, double targetLufs)
    {
        targetLufs = Math.Clamp(double.IsFinite(targetLufs) ? targetLufs : -14, -70, 0);
        var gainDb = targetLufs - m.I;
        if (double.IsFinite(m.TP)) gainDb = Math.Min(gainDb, PeakCeilingDb - m.TP); // boost only into headroom
        return Math.Round(gainDb, 2);
    }
    // the highest a boosted item's true peak may go (dBTP) — Spotify's 1 dB headroom
    private const double PeakCeilingDb = -1.0;

    // ---- a WE scene's loudness, per audio configuration: estimated offline, learned live (liascape-player) ----
    // LibMeta.SceneLoudness[fingerprint] = {estimate, live} (.claude/rules/backend/library.md § Loudness). The fingerprint is the offline
    // estimator's (`liascape-player scene-loudness`, SceneLoudnessPlanner) of the scene's sound under its user
    // properties: toggling a sound off and back on returns to the measurement that configuration already had, a
    // never-played combination starts from its estimate. The player measures (BS.1770, pre-gain, AUDIBLE play —
    // docs/player/modules/scene-loudness.md; one measurement per (path, `loudness_key`)): the first report
    // after ~60 s, then one per further 60 s and at the end of each play, each covering EVERY play of that
    // configuration so far, until its cap (30 min). The resolver turns the applied value into the scene source's
    // `gain.normalize` (LiascapePlayerMedia.SceneNormalizeDb).
    // - A report's configuration = its `key` (the source's `loudness_key`), else (a source that had none — never
    //   estimated) the item's current one, else "".
    // - The live measurement (state, seconds, partial) is replaced by any report covering MORE audible seconds
    //   (reports are cumulative: a lost one is made up by the next; two sources of one scene at once keep the longer).
    // - The APPLIED value (LoudnessI, LoudnessTP) = the CURRENT configuration's live measurement once it has one,
    //   else its estimate; within one configuration it moves only when it changed ≥ ApplyHysteresisLu (0.5 LU / dB)
    //   — it is what a NEW play of the scene starts with: a play in progress keeps its own `gain.normalize`
    //   (LiascapePlayerMedia.NormalizePin — set once per play); a change of configuration jumps to the new
    //   one's value (another sound). A report of another configuration (an old key's end report after a property
    //   change) is stored under it and applies nothing.
    // Returns (stored: `m` changed, applied: LoudnessI/TP changed — the next play's value). Pure (the self-test drives
    // it on a bare LibMeta).
    // - WindowReached (docs/decisions.md § "Set scene normalization once per play"): this report made the CURRENT
    //   configuration's live measurement complete for the first time (before it: none or a partial) — the moment a play that started without a complete
    //   measurement sets its normalization, once (LiascapePlayerMedia.LandSceneNormalize). Every later report only
    //   refines the stored value: it applies from the next play on (player-adapter.md § Scenes → "Loudness").
    public const double ApplyHysteresisLu = 0.5;
    // `Lost`: the report isn't in the index (LibraryStore.SetMeta), whatever the rest says
    public readonly record struct SceneLoudnessMerge(bool Stored, bool Applied, bool WindowReached, bool Lost = false);
    public static (bool Stored, bool Applied) MergeSceneLoudness(LibMeta m, string? key, double lufs, double? peakDbfs,
        double seconds, bool complete, JsonElement? state = null)
    {
        var r = MergeSceneLoudnessReport(m, key, lufs, peakDbfs, seconds, complete, state);
        return (r.Stored, r.Applied);
    }

    public static SceneLoudnessMerge MergeSceneLoudnessReport(LibMeta m, string? key, double lufs, double? peakDbfs,
        double seconds, bool complete, JsonElement? state = null)
    {
        if (!double.IsFinite(lufs) || !double.IsFinite(seconds) || seconds <= 0) return default;
        string fp = !string.IsNullOrEmpty(key) ? key : m.SceneLoudnessFp ?? "";
        var e = SceneLoudnessEntryOf(m, fp, create: true)!;
        if (e.Live is { } old && seconds <= old.Seconds + 1e-9) return default;
        bool wasComplete = e.Live is { Partial: not true };
        double? peak = peakDbfs is double p && double.IsFinite(p) ? p : null;
        e.Live = new SceneLoudnessLive
        {
            State = state is { ValueKind: JsonValueKind.Object } s ? s.Clone() : null,
            Seconds = seconds, Lufs = lufs, PeakDbfs = peak, Partial = complete ? null : true,
        };
        m.LoudnessLRA = null; m.LoudnessThresh = null; m.LoudnessSkip = null;
        bool current = fp == (m.SceneLoudnessFp ?? "");
        bool applied = current && ApplySceneLoudness(m, jump: false);
        // the window of a configuration it has on one screen sets the sources there, as the entry's own does
        bool plays = current || (m.Screens?.Values.Any(v => v.SceneLoudnessFp == fp) ?? false);
        return new SceneLoudnessMerge(true, applied, plays && complete && !wasComplete);
    }

    // The offline estimate of configuration `fp` (the item's current props): stored in its entry, and `fp` becomes the
    // item's current configuration. The applied value follows: a new configuration jumps to its value (its live
    // measurement if it was played before, else this estimate); the same one moves by the 0.5 LU rule, and only when it
    // has no live measurement (an estimate never displaces live data). An item measured before it had any fingerprint
    // (reports under "") hands that measurement to `fp` the first time it gets one. Pure.
    public static (bool Stored, bool Applied) MergeSceneEstimate(LibMeta m, string fp, SceneLoudnessEstimate est)
    {
        if (string.IsNullOrEmpty(fp)) return (false, false);
        var e = SceneLoudnessEntryOf(m, fp, create: true)!;
        if (m.SceneLoudnessFp == null && e.Live == null && m.SceneLoudness!.TryGetValue("", out var unkeyed) && unkeyed.Live != null)
        {
            e.Live = unkeyed.Live;
            m.SceneLoudness.Remove("");
        }
        bool jump = m.SceneLoudnessFp != fp;
        e.Estimate = est;
        m.SceneLoudnessFp = fp;
        return (true, ApplySceneLoudness(m, jump));
    }

    // The current configuration's entry (`create` adds an empty one).
    public static SceneLoudnessEntry? SceneLoudnessEntryOf(LibMeta m, string? fp, bool create = false)
    {
        fp ??= "";
        if (m.SceneLoudness?.TryGetValue(fp, out var e) == true) return e;
        if (!create) return null;
        m.SceneLoudness ??= new();
        return m.SceneLoudness[fp] = new SceneLoudnessEntry();
    }

    // (lufs, peak, estimated) of the current configuration: its live measurement, else its estimate; null = nothing.
    public static (double? Lufs, double? Peak, bool Estimated)? SceneLoudnessTarget(LibMeta? m)
    {
        if (m == null || SceneLoudnessEntryOf(m, m.SceneLoudnessFp) is not { } e) return null;
        if (e.Live is { } l) return (l.Lufs, l.PeakDbfs, false);
        if (e.Estimate is { } est) return (est.Lufs, est.Lufs == null ? null : est.PeakDbfs, true);
        return null;
    }

    // LoudnessI/TP ← the current configuration's target: `jump` = exactly (a configuration change), else by the 0.5 LU
    // rule. A configuration with nothing (no estimate, never measured) leaves them as they are unless it's a jump
    // (another sound: nothing known = not normalized). Returns whether they changed.
    private static bool ApplySceneLoudness(LibMeta m, bool jump)
    {
        var t = SceneLoudnessTarget(m);
        double? lufs = t?.Lufs, peak = t?.Peak;
        if (t == null && !jump) return false;
        bool applied = false;
        if (jump)
        {
            applied = m.LoudnessI != lufs || m.LoudnessTP != peak;
            m.LoudnessI = lufs; m.LoudnessTP = peak;
            return applied;
        }
        if (lufs is not double nl) { applied = m.LoudnessI != null; m.LoudnessI = null; m.LoudnessTP = null; return applied; }
        if (m.LoudnessI is not double i || Math.Abs(nl - i) >= ApplyHysteresisLu) { m.LoudnessI = nl; applied = true; }
        if (m.LoudnessTP is not double tp ? peak != null : peak is not double np || Math.Abs(np - tp) >= ApplyHysteresisLu)
        {
            m.LoudnessTP = peak; applied = true;
        }
        return applied;
    }

    // Store a scene's loudness report in its index entry (a scene folder in the library only). Applied = the stored value
    // a NEW play of the scene starts with moved; WindowReached = the live sources set their normalization now, once.
    public static SceneLoudnessMerge StoreSceneLoudness(string scenePath, string? key, double lufs, double? peakDbfs,
        double seconds, bool complete, JsonElement? state = null)
    {
        // outside the library (Locate) or gone (trashed meanwhile): SetMeta writes nothing, `r` stays default
        if (!PlayerHelper.IsScenePath(scenePath)) return default;
        SceneLoudnessMerge r = default;
        LibraryStore.SetMeta(scenePath, m => (r = MergeSceneLoudnessReport(m, key, lufs, peakDbfs, seconds, complete, state)).Stored, out bool lost);
        return r with { Lost = lost };
    }

    // The card's loudness line (LibraryItem.Loudness*, WS `library-item-changed`): the applied LUFS of the current
    // configuration, whether it's the estimate, the measured seconds, the estimate's confidence + its first note when low.
    public readonly record struct SceneLoudnessInfo(double? Lufs, bool? Estimated, double? Seconds, string? Confidence, string? Note);
    public static SceneLoudnessInfo SceneLoudnessInfoOf(LibMeta? m)
    {
        if (m == null) return default;
        var e = SceneLoudnessEntryOf(m, m.SceneLoudnessFp);
        var est = e?.Estimate;
        bool? estimated = e?.Live != null ? false : est?.Lufs != null ? true : m.LoudnessI != null ? false : null;
        string? note = est?.Confidence == "low" && est.Notes is { Length: > 0 } n ? n[0] : null;
        return new SceneLoudnessInfo(m.LoudnessI, estimated, e?.Live?.Seconds, est?.Confidence, note);
    }

    // What a source of the scene continues (`loudness_seed`), with the configuration it belongs to (`loudness_key`):
    // the current configuration's live measurement, else its estimate's seed (10 s of audible play); null = nothing.
    public static JsonElement? SceneLoudnessSeed(string scenePath, string place) => SceneLoudnessSeedOf(LibraryStore.GetMeta(scenePath)?.At(place));
    public static Dictionary<string, OnScreen>? OnScreens(LibMeta? m) =>
        m?.Screens?.ToDictionary(s => s.Key, s => new OnScreen(s.Value.Volume, s.Value.Speed, s.Value.SceneProps is { Count: > 0 }), StringComparer.Ordinal);

    public static JsonElement? SceneLoudnessSeedOf(LibMeta? m)
    {
        if (m == null || SceneLoudnessEntryOf(m, m.SceneLoudnessFp) is not { } e) return null;
        if (e.Live?.State is { ValueKind: JsonValueKind.Object } s) return s;
        if (e.Estimate?.Seed is { ValueKind: JsonValueKind.Object } seed) return seed;
        return null;
    }

    private static readonly System.Collections.Concurrent.ConcurrentDictionary<string, byte> _measuring = new();

    // What an entry's loudness is worth for the file at its path now (`file`: FileStamp.Of, null = not there).
    //   Keep: it is that file's, or nothing can be measured now. Adopt: measured before LibMeta.LoudnessFile was kept and
    //   nothing says the file changed since, so the value stands and the file is only noted. Measure: none yet, or another
    //   file's. An import's link whose file was replaced since the import says so itself: FileStamp gave it a time later
    //   than its own making.
    // Guard: scripts/test-preview-backfill.sh case 12
    private enum LoudnessIs { Keep, Adopt, Measure }
    private static bool HasLoudness(LibMeta? m) => LoudnessOf(m) != null || m?.LoudnessSkip == true;
    private static LoudnessIs LoudnessFor(string mediaPath, LibMeta? m, string? file)
    {
        if (file == null || (HasLoudness(m) && m!.LoudnessFile == file)) return LoudnessIs.Keep;
        if (!HasLoudness(m) || m!.LoudnessFile != null) return LoudnessIs.Measure;
        bool relinked = FileStamp.IsLink(mediaPath) && Liascape.Web.LibraryFactsOps.BornMs(mediaPath) is { } born
            && FileStamp.WriteTime(mediaPath) > DateTimeOffset.FromUnixTimeMilliseconds(born).UtcDateTime.AddSeconds(1);
        return relinked ? LoudnessIs.Measure : LoudnessIs.Adopt;
    }
    private static bool AdoptLoudness(LibMeta m, string file)
    {
        if (!HasLoudness(m) || m.LoudnessFile != null) return false;
        m.LoudnessFile = file;
        return true;
    }

    // A file that couldn't be measured isn't tried again at every save and switch: after a while, when it changes, or at the
    // next start (a drive's read error and a busy machine pass).
    private static readonly System.Collections.Concurrent.ConcurrentDictionary<string, (string File, long At)> _unmeasured = new();
    private static bool TriedLately(string mediaPath, string file) =>
        _unmeasured.TryGetValue(mediaPath, out var t) && t.File == file && Environment.TickCount64 - t.At < 600_000;

    // Measure the file at an item's path unless its loudness is that file's already, and store it. Safe to fire-and-forget;
    // de-dups concurrent calls per path. Silent wallpapers (no audio stream) are marked LoudnessSkip so they're not re-probed
    // every time. A replaced file's old value stays, and plays, until the new one is measured.
    public static async System.Threading.Tasks.Task EnsureLoudnessAsync(string mediaPath)
    {
        if (LibraryStore.Locate(mediaPath) == null) return; // nowhere to keep it
        var meta = LibraryStore.GetMeta(mediaPath);
        if (FileStamp.Of(mediaPath) is not { } file) return;
        switch (LoudnessFor(mediaPath, meta, file))
        {
            case LoudnessIs.Keep: return;
            case LoudnessIs.Adopt: LibraryStore.SetMeta(mediaPath, m => AdoptLoudness(m, file), out _); return;
        }
        if (TriedLately(mediaPath, file)) return;
        if (!_measuring.TryAdd(mediaPath, 0)) return; // already in flight
        bool had = HasLoudness(meta), later = false, slot = false;
        try
        {
            if (had && FileStamp.ChangedWithin(mediaPath, Settle)) { later = true; return; }
            await _measureSlots.WaitAsync().ConfigureAwait(false);
            slot = true;
            if (FileStamp.Of(mediaPath) != file) { later = true; return; } // changed while it waited its turn
            bool? audio = await HasAudioAsync(mediaPath).ConfigureAwait(false);
            var r = audio == true ? await MeasureLoudnessAsync(mediaPath).ConfigureAwait(false) : null;
            // written since: this is of a half-written file, or of the one before
            if (FileStamp.Of(mediaPath) is var now && now != file) { later = now != null; return; }
            later = FileStamp.ChangedWithin(mediaPath, Settle); // its writer may only be pausing: one more look, at the file's state alone
            // it can't be read: nothing is known of it, so a value it had stays
            if (audio == null || audio == true && r == null) { _unmeasured[mediaPath] = (file, Environment.TickCount64); return; }
            bool sound = r is { } v && double.IsFinite(v.I); // a silent track is -inf: nothing to normalize, don't retry
            if (had) _loudnessBefore[mediaPath] = LoudnessOf(meta); // a player that has the old file open plays on with it
            bool kept = LibraryStore.SetMeta(mediaPath, m =>
            {
                m.LoudnessFile = file;
                m.LoudnessSkip = sound ? null : true;
                var of = sound ? r : null;
                m.LoudnessI = of?.I; m.LoudnessTP = of?.TP; m.LoudnessLRA = of?.LRA; m.LoudnessThresh = of?.Thresh;
            });
            if (!kept) { _unmeasured[mediaPath] = (file, Environment.TickCount64); return; }
            if (sound) PlayerHelper.OnLoudnessMeasured(mediaPath); // it may be playing un-normalized, or at the old file's gain, right now
            else if (had || r != null) LiascapePlayerMedia.ApplyLoudness(mediaPath); // it has no sound: "Sound from" passes it over
        }
        finally
        {
            if (slot) _measureSlots.Release();
            _measuring.TryRemove(mediaPath, out _);
            if (later) _ = EnsureLoudnessOnceWrittenAsync(mediaPath);
        }
    }

    // every way in shares them (a batch of replaced files, the backfill, what plays). 3 ffmpegs at once: measured over 12
    // library videos, 1 at a time 22.9 s, 2 14.5 s, 3 13.5 s, 4 12.9 s, 6 11.5 s — past 2-3 the run waits on its longest file,
    // not on cores
    private const int MeasureAtOnce = 3;
    private static readonly System.Threading.SemaphoreSlim _measureSlots = new(MeasureAtOnce);

    // The loudness of the file that was at the path before the one there now, for a source that still has that one open
    // (LiascapePlayerMedia's file it opened). null: not known (none, or another run of the backend measured the new one).
    private static readonly System.Collections.Concurrent.ConcurrentDictionary<string, Loudness?> _loudnessBefore = new();
    public static Loudness? LoudnessBefore(string mediaPath)
    {
        var m = LibraryStore.GetMeta(mediaPath);
        return m?.LoudnessFile is { } of && of != FileStamp.Of(mediaPath) ? LoudnessOf(m) : _loudnessBefore.GetValueOrDefault(mediaPath);
    }

    // A file changed this lately may still be being written (a download, a copy): only its state is looked at until it rests.
    private static readonly TimeSpan Settle = TimeSpan.FromSeconds(3);
    private static readonly System.Collections.Concurrent.ConcurrentDictionary<string, byte> _settling = new();
    private static async System.Threading.Tasks.Task EnsureLoudnessOnceWrittenAsync(string mediaPath)
    {
        if (!_settling.TryAdd(mediaPath, 0)) return;
        try { while (FileStamp.ChangedWithin(mediaPath, Settle)) await System.Threading.Tasks.Task.Delay(1000).ConfigureAwait(false); }
        finally { _settling.TryRemove(mediaPath, out _); }
        await EnsureLoudnessAsync(mediaPath).ConfigureAwait(false);
    }

    // Quick check for an audio stream (ffprobe). Assumes yes when it didn't answer (don't wrongly skip). null: it can't read
    // the file.
    private static async System.Threading.Tasks.Task<bool?> HasAudioAsync(string path)
    {
        var probe = await ChildProcess.RunAsync("ffprobe",
            ["-v", "error", "-select_streams", "a", "-show_entries", "stream=codec_type", "-of", "csv=p=0", path],
            TimeSpan.FromSeconds(15)).ConfigureAwait(false);
        return probe.Exit == null || probe.Out.Contains("audio") ? true : probe.Ok ? false : null;
    }

    // ffmpeg loudnorm pass 1 → JSON on stderr; parse the input_* fields (the file's measured loudness).
    public static async System.Threading.Tasks.Task<Loudness?> MeasureLoudnessAsync(string mediaPath)
    {
        if (!File.Exists(mediaPath)) return null;
        try
        {
            // -vn: loudness is audio-only, and decoding a 4K video's frames just to skip them is ~4× slower
            var pass = await ChildProcess.RunAsync("ffmpeg",
                ["-hide_banner", "-nostdin", "-vn", "-i", mediaPath, "-af", "loudnorm=I=-14:TP=-1.5:LRA=11:print_format=json", "-f", "null", "-"],
                TimeSpan.FromMinutes(2)).ConfigureAwait(false);
            // ended early (killed, a read error) it still prints what it has measured so far
            if (!pass.Ok || pass.Err.Contains("Input/output error")) return null;
            string err = pass.Err;
            // the JSON block is the last {...} in stderr
            int s = err.LastIndexOf('{'), e = err.LastIndexOf('}');
            if (s < 0 || e <= s) return null;
            using var doc = JsonDocument.Parse(err.Substring(s, e - s + 1));
            double G(string k)
            {
                var str = doc.RootElement.GetProperty(k).GetString()!;
                if (str == "-inf") return double.NegativeInfinity; // silent audio track → loudnorm reports -inf
                if (str == "inf") return double.PositiveInfinity;
                return double.Parse(str, System.Globalization.CultureInfo.InvariantCulture);
            }
            return new Loudness(G("input_i"), G("input_tp"), G("input_lra"), G("input_thresh"));
        }
        catch { return null; }
    }

    private static int _backfilling, _backfillAgain, _filesKick;
    private static long _lastBackfillKick;

    // Start the background backfill OFF the caller's thread (an `async` method runs synchronously up to
    // its first real await — with every item measured that was the whole scan, on `/settings`' request
    // thread). `force` = normalization was just switched on; otherwise at most once per 30 s (every
    // debounced slider save posts /settings) — still picks up items added while the app is open.
    public static void KickLoudnessBackfill(bool force)
    {
        long now = Environment.TickCount64, last = System.Threading.Interlocked.Read(ref _lastBackfillKick);
        if (!force && last != 0 && now - last < 30_000) return;
        System.Threading.Interlocked.Exchange(ref _lastBackfillKick, now);
        _ = System.Threading.Tasks.Task.Run(async () => { try { await BackfillLoudnessAsync().ConfigureAwait(false); } catch { } });
    }

    // An item's file was replaced (FileStamp.Replaced, a Workshop item rewritten): measured again in the background. One scan
    // for a burst of them, and for a file still being written, which says so at every look.
    public static void KickLoudnessForFiles()
    {
        if (System.Threading.Interlocked.Exchange(ref _filesKick, 1) == 1) return;
        _ = System.Threading.Tasks.Task.Run(async () =>
        {
            await System.Threading.Tasks.Task.Delay(Settle).ConfigureAwait(false);
            System.Threading.Interlocked.Exchange(ref _filesKick, 0);
            if (SettingsService.Load().NormalizeAudio) KickLoudnessBackfill(force: true);
        });
    }

    // Measure every un-measured library video, and every one whose file was replaced since, in the background — one ffmpeg at a time (gentle), so
    // clips are ready before they play instead of being measured lazily on first play. Runs while the
    // app is open when NormalizeAudio is on. Idempotent (skips measured) + single-flight (asked
    // for while one runs, it scans once more after it); stops early if normalization is turned off mid-scan.
    // The scan reads each source's index ONCE: parsing index.json (and settings.json) per item is
    // O(items × index size), ~0.3–0.5 s for a 300-item library, and `/settings` runs it on its request
    // thread on every save. EnsureLoudnessAsync re-reads an item's
    // entry before measuring, so a snapshot of the index is enough to decide what to skip.
    public static async System.Threading.Tasks.Task BackfillLoudnessAsync()
    {
        System.Threading.Interlocked.Exchange(ref _backfillAgain, 1);
        while (System.Threading.Volatile.Read(ref _backfillAgain) == 1)
        {
            if (System.Threading.Interlocked.Exchange(ref _backfilling, 1) == 1) return; // the running one sees _backfillAgain
            try { while (System.Threading.Interlocked.Exchange(ref _backfillAgain, 0) == 1) await BackfillLoudnessOnceAsync().ConfigureAwait(false); }
            finally { System.Threading.Interlocked.Exchange(ref _backfilling, 0); }
        }
    }

    private static async System.Threading.Tasks.Task BackfillLoudnessOnceAsync()
    {
        try
        {
            using var sem = new System.Threading.SemaphoreSlim(MeasureAtOnce); // none waits for a slot long after the switch-off
            var tasks = new List<System.Threading.Tasks.Task>();
            var indexes = new Dictionary<string, Dictionary<string, LibMeta>>();
            LibMeta? Meta(string path)
            {
                if (LibraryStore.Locate(path) is not { } loc) return null;
                if (!indexes.TryGetValue(loc.Source, out var idx)) indexes[loc.Source] = idx = LibraryStore.LoadIndex(loc.Source);
                return idx.GetValueOrDefault(loc.Key);
            }
            // listed first, so the top bar's progress line has its total (Web/LibraryOps.cs "video-loudness")
            var todo = new List<string>();
            var adopt = new List<(string Source, string Key, string File)>();
            foreach (var item in LoadAll())
            {
                if (item.IsScene || !IsVideoFile(item.VideoPath)) continue;
                var meta = Meta(item.VideoPath);
                if (FileStamp.Of(item.VideoPath) is not { } file) continue; // its drive is away
                switch (LoudnessFor(item.VideoPath, meta, file))
                {
                    case LoudnessIs.Adopt when LibraryStore.Locate(item.VideoPath) is { } at: adopt.Add((at.Source, at.Key, file)); break;
                    case LoudnessIs.Measure when !TriedLately(item.VideoPath, file): todo.Add(item.VideoPath); break;
                }
            }
            // one write for all of a source's
            foreach (var of in adopt.GroupBy(a => a.Source))
                LibraryStore.UpdateIndex(of.Key, idx => of.Count(a => idx.TryGetValue(a.Key, out var m) && AdoptLoudness(m, a.File)) > 0);
            int done = 0;
            if (todo.Count > 0) Liascape.Web.LibraryOps.Set("video-loudness", "measure", 0, todo.Count);
            foreach (var path in todo)
            {
                if (!SettingsService.Load().NormalizeAudio) break; // turned off mid-scan (checked before real work only)
                await sem.WaitAsync().ConfigureAwait(false);
                tasks.Add(System.Threading.Tasks.Task.Run(async () =>
                {
                    try { await EnsureLoudnessAsync(path).ConfigureAwait(false); }
                    finally
                    {
                        sem.Release();
                        Liascape.Web.LibraryOps.Set("video-loudness", "measure", System.Threading.Interlocked.Increment(ref done), todo.Count);
                    }
                }));
            }
            await System.Threading.Tasks.Task.WhenAll(tasks).ConfigureAwait(false);
        }
        catch { }
        finally { Liascape.Web.LibraryOps.End("video-loudness"); }
    }

    // ---------- LoadAll ----------
    // `timing`: GET /library's, which logs a slow answer's steps
    public static List<LibraryItem> LoadAll(LibraryTiming? timing = null)
    {
        var items = new List<LibraryItem>();
        if (!Directory.Exists(LibraryStore.Root)) return items;

        var ctx = new BuildContext(timing);
        foreach (var source in LibraryStore.Sources)
        {
            var dir = LibraryStore.SourceDir(source);
            if (!Directory.Exists(dir)) continue;
            var idx = ctx.Index(source);

            // Every item is a folder. SCENE = folder whose VideoPath IS the folder (no media file —
            // see PlayerHelper.IsScenePath); VIDEO/IMAGE = folder holding a media file. local/<id> is a
            // symlink, still a directory entry. Scene-ness: the index flag, else project.json type / scene.pkg / a preset.
            var itemDirs = SafeDirs(dir);
            timing?.Mark(LibraryTiming.Step.Items);
            foreach (var itemDir in itemDirs)
            {
                if (BuildItem(source, itemDir, idx.GetValueOrDefault(Path.GetFileName(itemDir)), ctx) is { } item) items.Add(item);
                timing?.Item(source, itemDir);
            }
        }
        return items;
    }

    // one item as LoadAll lists it (null: not in the library, or its media is gone)
    public static LibraryItem? LoadOne(string source, string key)
    {
        var itemDir = Path.Combine(LibraryStore.SourceDir(source), key);
        if (!Directory.Exists(itemDir)) return null;
        var ctx = new BuildContext();
        return BuildItem(source, itemDir, ctx.Index(source).GetValueOrDefault(key), ctx);
    }

    // the item that came from this address (LibMeta.SourceUrl), as LoadAll lists it (null: none, or its media is gone)
    public static LibraryItem? LoadFrom(string source, string sourceUrl) =>
        LibraryStore.LoadIndex(source).Where(e => e.Value.SourceUrl == sourceUrl).Select(e => LoadOne(source, e.Key)).FirstOrDefault(i => i != null);

    // items that aren't in the library's own folders (the trash's: LibraryTrash.List), as LoadAll would list them, over one
    // reading of the indexes: (source, the item's folder, its entry) → the item, null when its media is gone
    internal static Func<string, string, LibMeta?, LibraryItem?> ItemBuilder()
    {
        var ctx = new BuildContext();
        return (source, itemDir, meta) => BuildItem(source, itemDir, meta, ctx);
    }

    // What building items reads beyond each one's own entry, once per listing: each source's index (a preset's base is
    // another item, its title in that item's entry).
    private sealed class BuildContext(LibraryTiming? timing = null)
    {
        private readonly Dictionary<string, Dictionary<string, LibMeta>> _idx = new();
        public Dictionary<string, LibMeta> Index(string source)
        {
            if (_idx.TryGetValue(source, out var i)) return i;
            timing?.Mark(LibraryTiming.Step.Items);
            i = _idx[source] = LibraryStore.LoadIndex(source);
            timing?.Mark(LibraryTiming.Step.Indexes);
            return i;
        }
    }

    private static LibraryItem? BuildItem(string source, string itemDir, LibMeta? m, BuildContext ctx)
    {
        var key = Path.GetFileName(itemDir);
        if ((m?.IsScene ?? false) || IsSceneFolder(itemDir))
        {
            // the library's own copy of a scene: a `workshop/<id>` download, a `local/<id>` that is no longer a link
            // (KeepOwnCopy) — Steam's folder for it may be gone — or an imported Wallpaper Engine folder (its own copy, or a link
            // to the user's folder: revealed as the item's folder, which the file manager follows)
            bool owned = source is LibraryStore.Workshop or LibraryStore.Imported || (source == LibraryStore.Local && !IsSymlink(itemDir));
            // the folder name is a Workshop id only under workshop/ and local/; an imported folder's id is its index entry's
            var workshopId = source is LibraryStore.Workshop or LibraryStore.Local ? key : null;
            var preset = Presets.Read(itemDir) is { } pf ? PresetFactsOf(pf, m, m?.WorkshopId ?? workshopId, ctx) : null;
            return Build(itemDir, key, m, isScene: true, assetDir: itemDir,
                workshopId: workshopId, copiedSceneDir: owned ? itemDir : null, preset: preset,
                incomplete: IsWorkshopSource(source) && DownloadIncomplete(itemDir));
        }
        var media = ResolveItemMedia(itemDir, key, imported: source == LibraryStore.Imported);
        if (media == null) return null;
        // Not listed, and never deleted: a listing runs beside imports and downloads, and a file it saw a moment ago can be gone
        // because an import just renamed it, before the item has its index entry. A deletion here took such an item's folder with it.
        // Guard: scripts/test-folder-import.sh § meanwhile
        if (!File.Exists(media)) return null;
        return Build(media, key, m, isScene: false, itemDir,
            incomplete: IsWorkshopSource(source) && (DownloadIncomplete(itemDir) || FileLen(media) == 0));
    }

    // ---------- a Workshop download Steam left unfinished ----------
    // What the card and the sidebar say (the store's unplayableReasonOf reads the flag, these words are its)
    public const string IncompleteReason = "Download incomplete";
    // Why Apply / play-from refuse one (the CLI and the API's own words)
    public const string IncompleteApplyReason = "Its download is incomplete: Steam left its files empty. Redownload it from its sidebar.";

    // the folders whose files are Steam's Workshop download (a local/<id> link, or the library's own copy of one)
    static bool IsWorkshopSource(string source) => source is LibraryStore.Workshop or LibraryStore.Local;

    // An interrupted Steam download leaves an item's files in place but empty: project.json and scene.pkg 0 bytes (seen on a
    // real library: project.json, scene.pkg and preview.gif all empty). Incomplete = project.json there but empty or not a JSON
    // object, or the main file it names, or a scene.pkg, there with 0 bytes. A missing project.json alone isn't: a scene.pkg
    // without one plays (IsSceneFolder). Guard: scripts/test-item-actions.sh § incomplete
    public static bool DownloadIncomplete(string itemDir)
    {
        var pj = Path.Combine(itemDir, "project.json");
        if (File.Exists(pj))
        {
            string? file = null;
            try
            {
                if (FileLen(pj) <= 0) return true;
                using var doc = JsonDocument.Parse(File.ReadAllText(pj));
                if (doc.RootElement.ValueKind != JsonValueKind.Object) return true;
                if (doc.RootElement.TryGetProperty("file", out var f) && f.ValueKind == JsonValueKind.String) file = f.GetString();
            }
            catch { return true; }
            if (!string.IsNullOrEmpty(file) && FileLen(Path.Combine(itemDir, file)) == 0) return true;
        }
        return FileLen(Path.Combine(itemDir, "scene.pkg")) == 0;
    }

    // A library play path (a scene's folder, a video file in its item folder) that is a Workshop item Steam left unfinished:
    // read fresh at every gate (Apply, play-from, the pickers, a rotation's skip flag), as the crash mark is.
    public static bool IsIncompleteWorkshopItem(string path)
    {
        if (string.IsNullOrEmpty(path) || LibraryStore.Locate(path) is not { } loc || !IsWorkshopSource(loc.Source)) return false;
        var dir = Path.Combine(LibraryStore.SourceDir(loc.Source), loc.Key);
        if (!Directory.Exists(dir)) return false;
        return DownloadIncomplete(dir) || (!PlayerHelper.IsScenePath(path) && FileLen(path) == 0);
    }

    // -1 = no such file (or unreadable)
    static long FileLen(string path) { try { var fi = new FileInfo(path); return fi.Exists ? fi.Length : -1; } catch { return -1; } }

    // A workshop/local folder is a scene when project.json says type=scene (authoritative when present), else when it is
    // a Wallpaper Engine preset (no type: Presets.Read; it plays as its base scene), else when a compiled scene.pkg sits in
    // it. Web/imported folders have none → video/image.
    private static bool IsSceneFolder(string itemDir)
    {
        var pj = Path.Combine(itemDir, "project.json");
        if (File.Exists(pj))
        {
            try
            {
                using var doc = JsonDocument.Parse(File.ReadAllText(pj));
                if (doc.RootElement.TryGetProperty("type", out var t))
                    return string.Equals(t.GetString(), "scene", StringComparison.OrdinalIgnoreCase);
            }
            catch { }
            if (Presets.Read(itemDir) != null) return true;
        }
        return File.Exists(Path.Combine(itemDir, "scene.pkg"));
    }

    // A preset item's link to its base (Presets.StatusFor) and the base's title: the found base's own (its index entry's,
    // else its folder name, as its card shows it), else the one the preset's download saved (LibMeta.BaseTitle).
    private sealed record PresetFacts(string? BaseId, PresetStatus Status, string? BaseTitle);
    private static PresetFacts PresetFactsOf(PresetFile f, LibMeta? m, string? selfId, BuildContext ctx)
    {
        var st = Presets.WithWholeBase(Presets.StatusFor(f, selfId, m?.BaseKind, id => Presets.BaseDirOf(id, ctx.Index), Presets.KindOf));
        string? own = null;
        if (st.BaseDir is { } bd && LibraryStore.Locate(bd) is { } bl)
            own = ctx.Index(bl.Source).GetValueOrDefault(bl.Key)?.Title;
        return new PresetFacts(f.BaseId, st, own ?? m?.BaseTitle ?? (st.BaseDir is { } d ? Path.GetFileName(d) : null));
    }

    // the playable media inside an item folder: web/imported = <key>.<videoext>|png, or a still (StillName); workshop/local =
    // project.json "file".
    // imported: also <key>.gif (an imported animated gif), but only when nothing else is there: a URL download from an
    // unknown site lands in imported/ too, where <key>.gif is the preview of a video beside it (DownloadHelper), and a
    // video link that broke must still read as broken, never as its preview.
    private static string? ResolveItemMedia(string itemDir, string key, bool imported = false)
    {
        var pj = Path.Combine(itemDir, "project.json");
        if (File.Exists(pj))
        {
            try
            {
                using var doc = JsonDocument.Parse(File.ReadAllText(pj));
                if (doc.RootElement.TryGetProperty("file", out var f) && f.GetString() is { Length: > 0 } file)
                    return Path.Combine(itemDir, file);
            }
            catch { }
        }
        foreach (var ext in VideoExts)
        {
            var p = Path.Combine(itemDir, key + ext);
            if (File.Exists(p)) return p;
        }
        foreach (var ext in StillExts)
        {
            var p = Path.Combine(itemDir, StillName(key, ext));
            if (File.Exists(p)) return p;
        }
        // `<key>.png`: a library can hold stills an earlier import wrote under that name, and they stay shown; the pre-release
        // no-compat rule covers state-file formats, never a user's media. Looked for after a still's own name, so a re-import
        // that wrote one beside it is what plays. Guard: scraper-selftest "download: a still beside an earlier import's png"
        var png = Path.Combine(itemDir, key + ".png");
        if (File.Exists(png)) return png;
        // fall back to the first video file in the folder (workshop folder may name the file arbitrarily)
        if (SafeFiles(itemDir, "*").FirstOrDefault(IsVideoFile) is { } video) return video;
        var gif = Path.Combine(itemDir, key + ".gif");
        return imported && File.Exists(gif) ? gif : null;
    }

    private static LibraryItem Build(string media, string key, LibMeta? m, bool isScene,
        string? assetDir = null, string? workshopId = null, string? copiedSceneDir = null, PresetFacts? preset = null,
        bool incomplete = false)
    {
        m ??= new LibMeta();
        string folder = assetDir ?? Path.GetDirectoryName(media) ?? "";
        DateTime added; try { var fi = new FileInfo(media); added = fi.CreationTime.Year <= 1970 ? fi.LastWriteTime : fi.CreationTime; } catch { added = DateTime.Now; }
        if (m.AddedAt is long at) added = DateTimeOffset.FromUnixTimeSeconds(at).LocalDateTime;
        var loud = isScene || m.IsScene ? SceneLoudnessInfoOf(m) : default;
        // the index's (Steam's, saved at download or asked for an auto-imported item) win; until they're known the item's
        // own project.json speaks
        var steamTags = m.Tags is { Length: > 0 } st ? st : null;
        var age = m.AgeRating ?? WorkshopTags.AgeOf(steamTags);
        var proj = steamTags == null || age == null ? ProjectFactsOf(folder) : default;
        var (tags, resolution) = WithFrameSize(steamTags ?? proj.Tags, m);
        var thumbPath = FindThumb(folder, key);
        var animPath = FindAnimated(folder, key);
        return new LibraryItem
        {
            Title = m.Title ?? key,
            VideoPath = media,
            ThumbnailPath = thumbPath,
            AnimatedThumbnailPath = animPath,
            // a preset's own picture slots (files/) too: replaced at the same path, they change its stamp, which tells an open
            // sidebar to read its properties again. Guard: probe-sidebar lib:sceneFile:updated
            // So does a scene's project.json, which holds its properties. Guard: probe-sidebar lib:propsUpdated
            FilesVersion = FilesVersionOf(new[] { thumbPath, animPath, media }.Concat(isScene || m.IsScene || preset != null ? [Path.Combine(folder, "project.json")] : []).Concat(preset != null ? SafeFiles(Path.Combine(folder, "files"), "*").Order(StringComparer.Ordinal) : []).ToArray()),
            ScenePropsVersion = ScenePropsVersionOf(m),
            SourceId = m.SourceUrl ?? m.WorkshopId ?? workshopId,
            IsScene = isScene || m.IsScene,
            WorkshopId = m.WorkshopId ?? workshopId,
            CopiedSceneDir = copiedSceneDir,
            HasCrashed = m.Crashed || CrashedKept(media),
            FontStandIns = isScene || m.IsScene ? m.FontStandIns : null,
            IsWhitelisted = m.Whitelist,
            VolumeOverride = m.Volume,
            SpeedOverride = m.Speed,
            Screens = OnScreens(m),
            AddedAt = added,
            LoudnessLufs = loud.Lufs, LoudnessEstimated = loud.Estimated, LoudnessSeconds = loud.Seconds,
            LoudnessConfidence = loud.Confidence, LoudnessNote = loud.Note,
            Resolution = m.Resolution ?? resolution, AgeRating = age ?? proj.Age, YoutubeUrl = m.YoutubeUrl, PageUrl = m.PageUrl,
            AuthorName = m.AuthorName, Description = m.Description, FileSizeBytes = m.FileSizeBytes, DiskBytes = m.DiskBytes,
            Subscriptions = m.Subscriptions, Favorites = m.Favorites, Tags = tags,
            OffWorkshop = steamTags == null && m.TagsCheckedAt != null,
            WatchedFrom = m.WatchedFrom,
            IsPreset = preset != null, BaseWorkshopId = preset?.BaseId, BasePath = preset?.Status.BaseDir,
            BaseTitle = preset?.BaseTitle, PresetReason = preset?.Status.Reason,
            DownloadIncomplete = incomplete,
        };
    }

    // The item's resolution for the filter column and the sidebar: Steam's resolution tag when it has one; else the size read
    // from the file (LibMeta.FrameSize), as the Workshop's resolution tag it falls in, added to the tags, and as "W x H".
    // Guard: scripts/test-library-facts.sh § frame sizes
    private static (string[]? Tags, string? Resolution) WithFrameSize(string[]? tags, LibMeta m)
    {
        if (tags?.FirstOrDefault(WorkshopTags.IsResolution) is { } res) return (tags, res);
        if (FrameSizeOf(m) is not var (w, h)) return (tags, null);
        return (WorkshopTags.ResolutionTagOf(w, h) is { } tag ? [.. tags ?? [], tag] : tags, $"{w} x {h}");
    }

    public static (int W, int H)? FrameSizeOf(LibMeta m)
    {
        var p = m.FrameSize?.Split(" x ");
        return p is [var a, var b] && int.TryParse(a, out var w) && int.TryParse(b, out var h) && w > 0 && h > 0 ? (w, h) : null;
    }

    // A WE item folder's age rating + tags from its project.json (WorkshopTags.FromProject), for the UI's filter column.
    // Read, never written to the index: Steam may update the file under a local/<id> link, and an old index needs nothing
    // new. PERF: cached per file by its write time — every library read (a sidebar close re-reads it) would otherwise
    // parse ~300 files again.
    private static readonly System.Collections.Concurrent.ConcurrentDictionary<string, (DateTime At, string? Age, string[]? Tags, string? Video)> _projFacts = new();
    // Video: the file a video's project.json names.
    private static (string? Age, string[]? Tags, string? Video) ProjectFactsOf(string folder)
    {
        var pj = Path.Combine(folder, "project.json");
        DateTime at;
        try { if (!File.Exists(pj)) return default; at = File.GetLastWriteTimeUtc(pj); } catch { return default; }
        if (_projFacts.TryGetValue(pj, out var hit) && hit.At == at) return (hit.Age, hit.Tags, hit.Video);
        (string? Age, string[]? Tags, string? Video) facts = default;
        try
        {
            using var doc = JsonDocument.Parse(File.ReadAllText(pj));
            var (age, tags) = WorkshopTags.FromProject(doc.RootElement);
            facts = (age, tags.Length > 0 ? tags : null,
                doc.RootElement.TryGetProperty("type", out var t) && t.ValueKind == JsonValueKind.String && string.Equals(t.GetString(), "video", StringComparison.OrdinalIgnoreCase)
                && doc.RootElement.TryGetProperty("file", out var f) && f.ValueKind == JsonValueKind.String && f.GetString() is { Length: > 0 } video ? video : null);
        }
        catch { }
        _projFacts[pj] = (at, facts.Age, facts.Tags, facts.Video);
        return facts;
    }

    // A scene item's preview image (its folder IS its play path) — liascape-player shows it while no frame exists.
    // Many WE scenes ship only a preview.gif (mpv shows that too).
    public static string? PreviewImageOf(string sceneDir)
    {
        if (string.IsNullOrEmpty(sceneDir)) return null;
        var key = Path.GetFileName(sceneDir.TrimEnd('/'));
        return FindThumb(sceneDir, key) ?? FindAnimated(sceneDir, key);
    }

    // The stamp of the files an item's card and sidebar load (its pictures and its own file, a scene's project.json: size + write
    // time, a scene's folder skipped), which the UI puts in their media URLs (`fv`): a file rewritten at the same path (Steam re-downloading it, a
    // Redownload) gets a new URL, so the window's image cache never keeps showing the old picture. The backend's own caches
    // key on the file's write time already (ServerHost.LocalHash, ClipStore); it ignores `fv`. A link's: FileStamp.
    // Guard: --probe probe-sidebar.js lib:thumbFollows, scripts/test-item-actions.sh § files changed
    public static string FilesVersionOf(params string?[] files)
    {
        var sb = new System.Text.StringBuilder();
        foreach (var f in files)
        {
            if (string.IsNullOrEmpty(f)) { sb.Append('-'); continue; }
            try { var fi = new FileInfo(f); sb.Append(fi.Exists ? $"{FileStamp.WriteTime(fi).Ticks}.{fi.Length}" : "x"); } catch { sb.Append('x'); }
            sb.Append('|');
        }
        return Stamp(sb.ToString());
    }

    private static string Stamp(string of) =>
        Convert.ToHexString(System.Security.Cryptography.SHA256.HashData(System.Text.Encoding.UTF8.GetBytes(of)))[..10].ToLowerInvariant();

    // LibraryItem.ScenePropsVersion. Guard: scripts/test-item-actions.sh § files changed
    public static string? ScenePropsVersionOf(LibMeta? m)
    {
        var own = new SortedDictionary<string, Dictionary<string, JsonElement>>(StringComparer.Ordinal);
        if (m?.SceneProps is { Count: > 0 } all) own[""] = all;
        foreach (var (place, v) in m?.Screens ?? []) if (v.SceneProps is { Count: > 0 } here) own[place] = here;
        return own.Count == 0 ? null : Stamp(JsonSerializer.Serialize(own));
    }

    // thumbnail in an item folder: <key>.jpg (web/imported) or preview.* (workshop/local Steam folder)
    private static string? FindThumb(string folder, string key)
    {
        foreach (var name in new[] { key + ".jpg", key + ".jpeg", key + ".png", "preview.jpg", "preview.png", "preview.jpeg" })
        {
            var p = Path.Combine(folder, name);
            if (File.Exists(p)) return p;
        }
        return null;
    }

    private static string? FindAnimated(string folder, string key)
    {
        foreach (var name in new[] { key + ".gif", key + ".webp", "preview.gif", "preview.webp" })
        {
            var p = Path.Combine(folder, name);
            if (File.Exists(p)) return p;
        }
        return null;
    }

    // ---------- a Workshop item whose Steam library moved ----------
    // Steam moves Wallpaper Engine, its Workshop items with it, to another of its libraries: a `local/<id>` link then points at
    // a folder that is gone (or that the move left empty, or without its video). Such a link follows to the item's folder in
    // another Steam library: the same Workshop id (a link's name), in a folder that can only be Steam's
    // (WorkshopDownloader.SteamWorkshopRoots), with all its files there. The item's path stays, so its index entry, the
    // playlists, the session and a preset's base need no change. Nothing found = nothing touched: a drive that is away, a move
    // not done yet and an item Steam deleted look the same from here, and the link waits. Never one queued for unsubscribing,
    // whose folders are only what Steam still has to delete, and never one that isn't Liascape's
    // (SteamsLink): the user made that one. Under the index lock, which a trash's move holds too (another process's as well): a
    // link trashed or changed meanwhile stays as it is. → the ids that followed. Guard: scripts/test-library-facts.sh § 12
    public static List<string> FollowMovedLinks(string workshopPath, string? onlyId = null)
    {
        var followed = new List<string>();
        // a few stats a link: this runs every minute (Web/FolderWatch.cs)
        static bool There(string dir) => ProjectFactsOf(dir).Video is { } video ? File.Exists(Path.Combine(dir, video))
            : File.Exists(Path.Combine(dir, "project.json")) || File.Exists(Path.Combine(dir, "scene.pkg"));
        // the new links are made in the trash's staging, then renamed over the old ones: no moment without the item
        var stage = Path.Combine(TrashPath, $"link-{Guid.NewGuid():N}");
        // never throws: an Undo (AppOps.RestoreUndo) still has the playlist to put back after it
        try
        {
            var gone = LinksIn(LibraryStore.SourceDir(LibraryStore.Local))
                .Where(l => l.Name.All(char.IsAsciiDigit) && (onlyId == null || l.Name == onlyId) && !There(l.FullName)).ToList();
            if (gone.Count == 0) return followed;
            var idx = LibraryStore.LoadIndex(LibraryStore.Local);
            gone.RemoveAll(l => !SteamsLink(l.FullName, idx.GetValueOrDefault(l.Name)?.LinkedTo, workshopPath));
            if (gone.Count == 0) return followed;
            // never a relative Wallpaper Engine folder: it counts from the working directory, a link's target from the link's folder
            var roots = WorkshopDownloader.SteamWorkshopRoots(workshopPath).Where(Path.IsPathFullyQualified).ToList();
            var blocked = WorkshopUnsubQueue.SnapshotBlockedSet();
            var moves = new List<(string Id, string Link, string Was, string Now)>();
            foreach (var l in gone)
                if (!blocked.Contains(l.Name) && l.LinkTarget is { } was
                    && roots.Select(r => Path.Combine(r, l.Name)).FirstOrDefault(d => SteamCopyWhole(d, l.Name) && !DownloadIncomplete(d)) is { } now)
                    moves.Add((l.Name, l.FullName, was, now));
            if (moves.Count == 0) return followed;
            Directory.CreateDirectory(stage);
            LibraryStore.UpdateIndex(LibraryStore.Local, idx =>
            {
                foreach (var (id, link, was, now) in moves)
                {
                    if (new FileInfo(link).LinkTarget != was || There(link)) continue; // changed, or its drive is back
                    var next = Path.Combine(stage, id);
                    try { File.CreateSymbolicLink(next, now); }
                    catch (Exception e) { Console.WriteLine($"library: {id}: its Steam library moved, but its link can't be made: {e.Message}"); continue; }
                    // rename(2), as File.Move refuses a link to a folder; it never replaces a folder (the library's own copy)
                    if (rename(next, link) == 0) { followed.Add(id); if (idx.GetValueOrDefault(id) is { } m) m.LinkedTo = now; Console.WriteLine($"library: {id}: Steam moved it, its link follows: {was} -> {now}"); }
                    else Console.WriteLine($"library: {id}: its Steam library moved, but its link can't be replaced: {System.Runtime.InteropServices.Marshal.GetLastPInvokeErrorMessage()}");
                }
                return followed.Count > 0; // written though no entry changed: whoever listens for an item that came back hears it (LibraryStore.Saved)
            });
        }
        catch (Exception e) { Console.WriteLine($"library: following a moved Steam library failed: {e.Message}"); }
        finally { TryDeleteDir(stage); }
        return followed;
    }

    // `link` leads to `target` from now on: made apart and renamed over it, so there is a link at every moment. Throws.
    internal static void Relink(string link, string target, string stage)
    {
        Directory.CreateDirectory(stage);
        var next = Path.Combine(stage, "link");
        File.CreateSymbolicLink(next, target);
        if (rename(next, link) != 0) throw new IOException($"{link} can't be replaced: {System.Runtime.InteropServices.Marshal.GetLastPInvokeErrorMessage()}");
    }
    [System.Runtime.InteropServices.DllImport("libc", SetLastError = true)]
    private static extern int rename(
        [System.Runtime.InteropServices.MarshalAs(System.Runtime.InteropServices.UnmanagedType.LPUTF8Str)] string from,
        [System.Runtime.InteropServices.MarshalAs(System.Runtime.InteropServices.UnmanagedType.LPUTF8Str)] string to);

    // Is a `local/<id>` link Liascape's, leading into Steam's Workshop folder, there or not? It leads where Liascape linked it
    // (`made`: its entry's LinkedTo), whatever that folder is called; else, with nothing recorded of it, into the folder the
    // setting names or a Steam library's own Workshop folder. Any other is the user's, and stays as it is.
    // Guard: scripts/test-library-facts.sh § 12, scripts/test-trash-view.sh § steam
    internal static bool SteamsLink(string link, string? made, string workshopPath)
    {
        try
        {
            if (new FileInfo(link).LinkTarget is not { } to) return false;
            if (to == made) return true;
            to = Path.TrimEndingDirectorySeparator(Path.GetFullPath(to, Path.GetDirectoryName(link)!));
            if (Path.GetFileName(to) != Path.GetFileName(link) || Path.GetDirectoryName(to) is not { } root) return false;
            return InSteamLibrary(root) || InSteamLibrary(DownloadHelper.RealPath(root))
                || (Path.IsPathFullyQualified(workshopPath) && Path.TrimEndingDirectorySeparator(Path.GetFullPath(workshopPath)) == root);
        }
        catch { return false; }
        static bool InSteamLibrary(string root) => root.EndsWith($"/steamapps/workshop/content/{SteamCommunity.AppId}", StringComparison.OrdinalIgnoreCase);
    }

    // the links in a folder, those whose target is gone too (which Directory.GetDirectories leaves out)
    private static List<FileSystemInfo> LinksIn(string dir)
    { try { return new DirectoryInfo(dir).GetFileSystemInfos().Where(e => e.LinkTarget != null).ToList(); } catch { return []; } }

    // ---------- WE auto-import → local/<id> ----------
    public static List<string> SyncWallpaperEngine(string workshopPath, bool allowScenes, bool copyFilesInsteadOfSymlinking)
    {
        var added = new List<string>();
        if (string.IsNullOrEmpty(workshopPath) || !Directory.Exists(workshopPath)) return added;
        var localDir = LibraryStore.SourceDir(LibraryStore.Local);
        Directory.CreateDirectory(localDir);
        WorkshopDownloader.UnblockSubscribedAgain(SettingsService.Load());
        var adds = new Dictionary<string, LibMeta>(); // applied under the index lock at the end
        // LinkedTo only for a link made here: one that was there meanwhile is someone else's
        static string? Linked(string link, string dir)
        {
            if (Directory.Exists(link) || File.Exists(link)) return null;
            File.CreateSymbolicLink(link, dir);
            return dir;
        }
        var have = ExistingWorkshopIds();
        var blocked = WorkshopUnsubQueue.SnapshotBlockedSet();

        foreach (var dir in SafeDirs(workshopPath))
        {
            var id = Path.GetFileName(dir);
            if (have.Contains(id) || blocked.Contains(id)) continue;
            string? type = null, file = null, title = null;
            bool hasScenePkg = File.Exists(Path.Combine(dir, "scene.pkg"));
            var pj = Path.Combine(dir, "project.json");
            if (File.Exists(pj))
            {
                try { using var doc = JsonDocument.Parse(File.ReadAllText(pj)); var r = doc.RootElement;
                    type = r.TryGetProperty("type", out var t) ? t.GetString() : null;
                    file = r.TryGetProperty("file", out var f) ? f.GetString() : null;
                    title = r.TryGetProperty("title", out var ti) ? ti.GetString() : null; }
                catch { continue; }
            }
            else if (!hasScenePkg) continue;

            bool isVideo = string.Equals(type, "video", StringComparison.OrdinalIgnoreCase) && !string.IsNullOrEmpty(file);
            // a preset (no type, a `preset` object, its base's Workshop id) comes in like a scene, with scene support only;
            // one naming no Workshop id isn't a subscription's preset. Guard: scripts/test-presets.sh § 1 auto-import
            bool isScene = string.Equals(type, "scene", StringComparison.OrdinalIgnoreCase) || (type == null && hasScenePkg)
                || (type == null && Presets.Read(dir) is { BaseId: not null });

            if (isVideo)
            {
                if (!File.Exists(Path.Combine(dir, file!))) continue;
                var link = Path.Combine(localDir, id);
                string? made; try { made = Linked(link, dir); } catch { continue; }
                adds[id] = new LibMeta { Title = SanitizeName(title) is { Length: > 0 } st ? st : id, WorkshopId = id, LinkedTo = made };
                added.Add(Path.Combine(link, file!));
            }
            else if (isScene && allowScenes)
            {
                var link = Path.Combine(localDir, id);                          // local/<id> → WE dir; the folder IS the scene
                string? made; try { made = Linked(link, dir); } catch { continue; }
                adds[id] = new LibMeta { Title = SanitizeName(title) is { Length: > 0 } st2 ? st2 : id, WorkshopId = id, IsScene = true, LinkedTo = made };
                added.Add(link);
            }
        }
        if (adds.Count > 0)
            // an entry already there (another process's same sync, a link the user removed by hand) keeps what the user set on it
            LibraryStore.UpdateIndex(LibraryStore.Local, idx => { foreach (var (id, m) in adds) if (!idx.TryAdd(id, m) && m.LinkedTo != null) idx[id].LinkedTo = m.LinkedTo; return true; });
        return added;
    }

    // Steam's folder holds the item whole: its project.json and its media (or a scene, or a preset: its project.json is all
    // of it, its base is another item). Steam moves a download in from its staging folder only at the end, so a folder here
    // isn't half-written.
    private static bool SteamCopyWhole(string dir, string id)
    {
        if (!Directory.Exists(dir) || !File.Exists(Path.Combine(dir, "project.json"))) return false;
        // (a scene.pkg left in a video's folder says nothing about the video)
        if (IsSceneFolder(dir) && (File.Exists(Path.Combine(dir, "scene.pkg")) || Presets.Read(dir) != null)) return true;
        return ResolveItemMedia(dir, id) is { } media && File.Exists(media);
    }

    // the Workshop ids the library already has: workshop/ + local/ folder names, and an imported item's Workshop id (a
    // backed-up Workshop folder brought in by the folder import). A subscription to an item imported that way adds no
    // `local/<id>` beside it: the imported item stays the one item (its files the user's own: a link to their folder or a
    // copy, never Steam's), and Steam's folder is the subscription's alone. Deleting or unsubscribing either side touches
    // only its own files (a link is unlinked, Steam removes its folder); once the imported item is gone, the next pass
    // links Steam's folder as usual. Guard: scripts/test-folder-import.sh § subscribed
    // A `local/<id>` link whose folder is away counts: the item is the library's, its entry with it (FollowMovedLinks).
    private static HashSet<string> ExistingWorkshopIds()
    {
        var ids = new HashSet<string>(StringComparer.Ordinal);
        foreach (var src in new[] { LibraryStore.Workshop, LibraryStore.Local })
            foreach (var d in SafeDirs(LibraryStore.SourceDir(src)))
                ids.Add(Path.GetFileName(d));
        foreach (var l in LinksIn(LibraryStore.SourceDir(LibraryStore.Local))) ids.Add(l.Name);
        foreach (var (_, m) in LibraryStore.Held(LibraryStore.Imported))
            if (m.WorkshopId is { Length: > 0 } w) ids.Add(w);
        return ids;
    }

    // ---------- trash / delete / restore ----------
    public static string TrashPath => Path.Combine(LibraryStore.Root, ".trash");

    // the trashes and Undos started and finished in this process (SceneFiles.Release deletes nothing while one runs)
    private static long _movesStarted, _movesDone;
    public static (long Started, long Done) Moves =>
        (System.Threading.Interlocked.Read(ref _movesStarted), System.Threading.Interlocked.Read(ref _movesDone));

    // → false: neither its folder nor an entry was there to trash (another delete took it), and the batch holds nothing of it.
    // `gone`: called under the index lock as soon as it has left, so a second delete, which waits for that lock, knows of the first
    public static bool Trash(LibraryItem item, string batchDir, Action? gone = null)
    {
        System.Threading.Interlocked.Increment(ref _movesStarted);
        try { return TrashOne(item, batchDir, gone); }
        finally { System.Threading.Interlocked.Increment(ref _movesDone); }
    }

    private static bool TrashOne(LibraryItem item, string batchDir, Action? gone)
    {
        var loc = LibraryStore.Locate(item.VideoPath);
        if (loc == null) return false;
        var dest = Path.Combine(batchDir, loc.Value.Source);
        // Under the index lock, in this order: the index entry saved in the batch (so Undo can replay it), the item's folder
        // moved there (a local/ symlink moves itself, not its target; never the media file's parent: project.json may name a file
        // in a sub-folder, and `local/<id>/videos` moves out of Steam's own folder, through the link),
        // the entry dropped from the index. The saved entry is written before the index drops it (SceneFiles.Referenced
        // reads the two in an order that relies on it). The folder moves before the drop, so a step that fails leaves an
        // index nobody wrote: the entry needs no putting back, which another process's write, or the full disk that failed
        // the step, could spoil. It throws with the saved entry removed: the item stays in the library as it was, Undo never
        // offers it, and the caller says so. Guard: scripts/test-item-actions.sh § trash fails, § sub-folder
        var assetDir = LibraryStore.ItemDir(loc.Value);
        // tests only: `LIASCAPE_TEST_TRASH_SLOW=<key>=<ms>` makes that item's trash take that long (a big batch's), so a test can
        // run another request while a Delete from source is still between its queueing and its end
        if (Environment.GetEnvironmentVariable("LIASCAPE_TEST_TRASH_SLOW") is { } slow && slow.Split('=') is [var slowKey, var slowMs]
            && slowKey == loc.Value.Key && int.TryParse(slowMs, out var ms)) System.Threading.Thread.Sleep(ms);
        (string What, Exception Why)? failed = null;
        string inTrash = Path.Combine(dest, loc.Value.Key), entry = inTrash + ".meta.json";
        bool there = true, moved = false, dropped = false, written = false;
        // (the write itself inside an outer hold of the index lock: a folder it sends back is there again before anyone else looks)
        bool indexRead = LibraryStore.UpdateIndex(loc.Value.Source, _ => { LibraryStore.UpdateIndex(loc.Value.Source, idx =>
        {
            // an entry this build can't read is saved as the file keeps it (Raw), which Undo puts back byte for byte; an
            // item with no entry yet (it came after the background facts pass) gets a record with no details, or Undo,
            // which brings back only the folders a record names, would leave it in the trash.
            // Guard: scripts/test-library-facts.sh § 8
            idx.TryGetValue(loc.Value.Key, out var meta);
            var kept = meta == null ? LibraryStore.KeptEntry(idx, loc.Value.Key) : null;
            bool folder = Directory.Exists(assetDir) || IsSymlink(assetDir);
            // a record of nothing would be an Undo step that brings nothing back. Guard: scripts/test-item-actions.sh § the bar
            if (!folder && meta == null && kept == null) { there = false; return false; }
            // whole or not at all (a temp file beside it, renamed: its short name fits where the key's fills a file name)
            var part = Path.Combine(dest, $".{Guid.NewGuid():N}.tmp");
            try
            {
                Directory.CreateDirectory(dest); // here: another process that restores the batch's only item meanwhile takes the folder with it
                File.WriteAllText(part, JsonSerializer.Serialize(new TrashedEntry(loc.Value.Source, loc.Value.Key, item.IsScene, meta, kept?.Raw, kept?.Field,
                    item.Title, item.VideoPath, item.WorkshopId, DateTime.UtcNow, Liascape.Web.LibraryFactsOps.InodeOf(assetDir))));
                File.Move(part, entry, overwrite: true);
            }
            catch (Exception e) { failed = ("save its entry in", e); try { File.Delete(part); } catch { } }
            TestPause("LIASCAPE_TEST_TRASH_HELD", loc.Value.Key); // the record written, the folder still in the library
            // a link moves whether its target is there or not (an unplugged drive), or Undo would have none to bring back; a folder
            // already gone has nothing to move: its entry goes
            if (failed == null && folder)
                try { Directory.Move(assetDir, inTrash); moved = true; }
                catch (Exception e) { failed = ("move its folder to", e); }
            if (failed != null)
            {
                try { File.Delete(entry); } catch { }   // nothing in the trash stands for the item, a cut-short entry included
                return false;
            }
            return dropped = LibraryStore.DropEntry(idx, loc.Value.Key);
        }, out written);
            // an entry the index file still has (a full disk) names a folder that must be there: it goes back, and the item stays.
            // Guard: scripts/test-trash-view.sh § index
            if (dropped && !written && moved)
                try { Directory.Move(inTrash, assetDir); File.Delete(entry); failed = ("take its entry out of the index, back from", new IOException($"{loc.Value.Source}/index.json can't be written")); }
                catch (Exception e) { Console.WriteLine($"library: {loc.Value.Source}/{loc.Value.Key}: in the trash with its entry still in the index: {e.Message}"); }
            if (there && failed == null) gone?.Invoke();
            return false;
        });
        // an index that can't be read: no record could be saved, so the item stays where it is. Guard: scripts/test-library-facts.sh § 10
        if (!indexRead) throw new IOException($"its library index ({loc.Value.Source}/index.json) can't be read: nothing trashed");
        if (failed is { } f)
        {
            Console.WriteLine($"library: {loc.Value.Source}/{loc.Value.Key} stays: couldn't {f.What} the trash: {f.Why.Message}");
            throw new IOException($"{loc.Value.Key}: couldn't {f.What} the trash: {f.Why.Message}", f.Why);
        }
        // a later item with that key starts unmarked (an Undo plays it again); one that stays keeps its mark.
        // Guard: player-selftest KeptEntryCrashAssertions
        if (there) ForgetCrashedKept(item.VideoPath);
        return there;
    }

    // Meta: the entry as read; Raw (+ the field that stopped it): one this build can't read, as the index file kept it;
    // neither: the item had no entry (its Undo brings back the folder alone). Title, VideoPath (its place in the library),
    // WorkshopId, DeletedAt: what the list of deleted wallpapers shows and a restore after a restart needs (LibraryTrash);
    // null in a record an earlier build wrote. Inode: its folder's, which a move keeps: a folder of that name in the library is
    // this one (LibraryTrash.Mend). ListOnly: another copy of it was restored from the list since, so no Undo touches this one any
    // more (LibraryTrash.Supersede). Returning: a restore or an Undo began to move its folder back (LibraryTrash.Return)
    internal sealed record TrashedEntry(string Source, string Key, bool IsScene, LibMeta? Meta, string? Raw = null, string? RawField = null,
        string? Title = null, string? VideoPath = null, string? WorkshopId = null, DateTime? DeletedAt = null,
        ulong? Inode = null, bool ListOnly = false, bool Returning = false);

    // Turns a `local/<id>` link into Steam's Workshop folder into the library's own copy of that folder, at the same path, so
    // the item outlives the folder (Steam removes it after an unsubscribe: "Unsubscribe without deleting", Web/WorkshopSubOps.cs).
    // The path stays: the playlist, the playing item, the sidebar and its settings keep pointing at it. The copy is made in a
    // staging folder under the trash (CopyToTrash), then swapped in for the link. From just before the link goes the copy is
    // named keep-…, which no start clears: the item's path holds nothing until the copy is there. Only the link is ever removed: nothing inside Steam's folder is touched. False = nothing to do (not a link: already
    // the library's own); throws when the copy can't be made, the link left as it was.
    // Guard: scripts/test-steam-signin.sh § 3 i. (unsubscribe-keep)
    public static bool KeepOwnCopy(LibraryItem item)
    {
        if (LibraryStore.Locate(item.VideoPath) is not { } loc || loc.Source != LibraryStore.Local) return false;
        var link = Path.Combine(LibraryStore.SourceDir(loc.Source), loc.Key);
        if (!IsSymlink(link)) return false;
        var target = Directory.ResolveLinkTarget(link, returnFinalTarget: true)?.FullName;
        if (target == null || !Directory.Exists(target)) throw new IOException("its files are already gone from Steam's Workshop folder");
        var stage = Path.Combine(TrashPath, "keep-" + Guid.NewGuid().ToString("N")[..8]);
        var copy = CopyToTrash(target);
        try { Directory.Move(copy, stage); }
        catch { TryDeleteDir(copy); throw; }
        // the copy's files are new: its place in "date added" is the one it had through the link
        if (item.AddedAt.Year > 1970) LibraryStore.SetMeta(item.VideoPath, m => m.AddedAt ??= new DateTimeOffset(item.AddedAt).ToUnixTimeSeconds());
        // File.Delete on a link unlinks the link itself (never follows it)
        File.Delete(link);
        try { Directory.Move(stage, link); }
        catch
        {
            try { if (!Directory.Exists(link) && !File.Exists(link)) File.CreateSymbolicLink(link, target); } catch { }
            TryDeleteDir(stage);
            throw;
        }
        return true;
    }

    // A Workshop folder's copy, made in the library's trash; one that can't be made leaves nothing. Its name says that nothing
    // needs it: one the app died in is cleared by the next start (ImportService.LeftStages). So before the item a copy stands
    // for is moved or unlinked, the copy takes another name.
    // Guard: scripts/test-item-actions.sh § workshop copy
    internal static string CopyToTrash(string from)
    {
        string copy = Path.Combine(Directory.CreateDirectory(TrashPath).FullName, $"copy-{Guid.NewGuid():N}");
        try { CopyTree(from, copy); }
        catch { TryDeleteDir(copy); throw; }
        return copy;
    }

    // a folder's files by content, its sub-folders recursively; a linked sub-folder stays a link (following one could loop)
    internal static void CopyTree(string src, string dest)
    {
        Directory.CreateDirectory(dest);
        foreach (var file in Directory.GetFiles(src))
        {
            var to = Path.Combine(dest, Path.GetFileName(file));
            File.Copy(file, to);
            File.SetLastWriteTimeUtc(to, File.GetLastWriteTimeUtc(file));
        }
        foreach (var dir in Directory.GetDirectories(src))
        {
            var to = Path.Combine(dest, Path.GetFileName(dir));
            if (new DirectoryInfo(dir).LinkTarget is { } lt) File.CreateSymbolicLink(to, lt);
            else CopyTree(dir, to);
        }
    }

    // Puts a trash batch's items back. `Back`: the ones in the library again, as (source, key). `Taken`: the ones that can't
    // come back while another item holds their name. `Emptied`: the batch holds nothing any more; else what didn't come back is
    // still in it whole, folder and saved entry, for another Undo. `only`: the ones the Undo step still has; what else the batch
    // holds is the list's alone (Settings → Deleted wallpapers) and isn't touched.
    public static (HashSet<(string Source, string Key)> Back, HashSet<(string Source, string Key)> Taken, bool Emptied) RestoreBatch(string batchDir,
        IReadOnlySet<(string Source, string Key)>? only = null) => Restoring(() => RestoreAll(batchDir, only), () => ([], [], false));

    // One restore at a time, an Undo's batch or an item picked from the trash (LibraryTrash.Restore), in this process and in
    // any other: a record goes after the index lock is let go, and one whose folder is back would look cut short to the other
    // (LibraryTrash.Mend), which would let go of a record its folder may still need: moved back to the trash without it, it is in no
    // list. So nothing is restored without the lock: `busy` when another process holds it too long. The lock file is outside the
    // library, which may be on a drive that is away. Guard: scripts/test-trash-view.sh § busy
    private static readonly object _restoring = new();
    internal static T Restoring<T>(Func<T> work, Func<T> busy)
    {
        System.Threading.Interlocked.Increment(ref _movesStarted);
        try
        {
            lock (_restoring)
            {
                var file = Path.Combine(AppDirs.Data, "trash-restore");
                using var _ = FileLock.Hold(file);
                if (FileLock.Taken(file)) return work();
                Console.WriteLine("library: restore: another Liascape process is restoring; nothing was changed");
                return busy();
            }
        }
        finally { System.Threading.Interlocked.Increment(ref _movesDone); }
    }

    // An item is back once its folder is in the library AND its entry is in the index file. Only then does its saved entry
    // leave the trash (SceneFiles.Referenced relies on that order). One the library got again meanwhile is back as it is now, with
    // the saved entry's details; the trashed copy stays in the trash with its record, for the list: nothing here deletes a
    // wallpaper's files. Where the library has only a link, the trashed folder takes its place (LinkInPlace). One that can't be read, moved or written to the index stays in the batch, its folder moved back there: the
    // trash is the only copy of its files. So does one whose name another item took meanwhile (SameItem), and that item's folder
    // or link and its entry stay as they are; under another name the old one would lose everything that names it by its path
    // (docs/decisions.md). Guard: scripts/test-item-actions.sh § undo fails
    private static (HashSet<(string Source, string Key)> Back, HashSet<(string Source, string Key)> Taken, bool Emptied) RestoreAll(string batchDir,
        IReadOnlySet<(string Source, string Key)>? only)
    {
        var back = new HashSet<(string Source, string Key)>();
        var taken = new HashSet<(string Source, string Key)>();
        string[] sourceDirs;
        try { sourceDirs = Directory.Exists(batchDir) ? Directory.GetDirectories(batchDir) : []; }
        catch (Exception e) { Console.WriteLine($"library: undo: {batchDir} can't be read: {e.Message}"); return (back, taken, false); }
        // deleted together from both Workshop folders: both come back
        var pair = sourceDirs.Where(d => Path.GetFileName(d) is LibraryStore.Local or LibraryStore.Workshop).Select(d => SafeFiles(d, "*.meta.json").Select(Path.GetFileName)).ToList();
        var both = pair.Count == 2 ? pair[0].Intersect(pair[1]).ToHashSet() : [];
        foreach (var sourceDir in sourceDirs)
        {
            var source = Path.GetFileName(sourceDir);
            try
            {
                Directory.CreateDirectory(LibraryStore.SourceDir(source));
                // one hold of the index lock from the folders' move to their records' delete: another process's delete of a folder that
                // is back, but not its entry yet, would save no details, and this would drop the only record that has them.
                // Guard: scripts/test-trash-view.sh § delete during an Undo
                if (!LibraryStore.UpdateIndex(source, idx => { RestoreSource(source, sourceDir, only, both, idx, back, taken); return false; }))
                    Console.WriteLine($"library: undo: {source} stays in the trash: its library index can't be read");
            }
            catch (Exception e) { Console.WriteLine($"library: undo: {source} can't be restored: {e.Message}"); }
            foreach (var (_, key) in back.Where(b => b.Source == source)) LibraryTrash.DropDeadOther(source, key);
            try { Directory.Delete(sourceDir); } catch { } // empty folders only
        }
        LibraryTrash.DropEmpty(batchDir);
        // (a library that isn't there, its drive unmounted, says nothing about what the trash holds)
        return (back, taken, !Directory.Exists(batchDir) && Directory.Exists(LibraryStore.Root));
    }

    // One source's part of an Undo, under its index lock (RestoreAll)
    private static void RestoreSource(string source, string sourceDir, IReadOnlySet<(string Source, string Key)>? only, HashSet<string?> both, Dictionary<string, LibMeta> now,
        HashSet<(string Source, string Key)> back, HashSet<(string Source, string Key)> taken)
    {
        var target = LibraryStore.SourceDir(source);
        var ready = new List<(TrashedEntry Entry, string File, bool Moved, bool Held, bool Swapped)>();
        try
        {
            foreach (var entryFile in Directory.GetFiles(sourceDir, "*.meta.json"))
                try
                {
                    var e = JsonSerializer.Deserialize<TrashedEntry>(File.ReadAllText(entryFile));
                    if (only != null && !only.Contains((source, Path.GetFileName(entryFile)[..^".meta.json".Length]))) continue;
                    // a torn or edited entry must not name another folder than its own
                    if (e == null || Path.GetFileName(entryFile) != e.Key + ".meta.json") throw new JsonException("its saved entry names no item");
                    if (e.ListOnly) continue; // another copy came back from the list: that one's entry stays its own
                    string from = Path.Combine(sourceDir, e.Key), to = Path.Combine(target, e.Key); // scene + video both restore the folder
                    bool held = Directory.Exists(to) || File.Exists(to) || IsSymlink(to); // a link whose target is gone holds the name too
                    // a link goes back as a link, its target there or not. With neither a folder nor a link in the trash (it was gone
                    // when the item was deleted) the entry alone goes back, and counts as the item back
                    bool move = !held && (Directory.Exists(from) || IsSymlink(from));
                    if (!held && !both.Contains(Path.GetFileName(entryFile)) && LibraryTrash.InOther(source, e.Key, from))
                    {
                        taken.Add((source, e.Key));
                        Console.WriteLine($"library: undo: {source}/{e.Key} stays in the trash: the library has it in its other Workshop folder");
                        continue;
                    }
                    if (held && LinkInPlace(source, e, from, now))
                    {
                        LibraryTrash.Return(entryFile, e);
                        try { SwapIn(from, to); }
                        catch { LibraryTrash.Stay(entryFile, e, from); throw; }
                        ready.Add((e, entryFile, true, false, true));
                        continue;
                    }
                    if (move) LibraryTrash.Return(entryFile, e);
                    if (move && !MoveNew(from, to)) { LibraryTrash.Stay(entryFile, e, from); throw new IOException("its name was taken meanwhile"); }
                    ready.Add((e, entryFile, move, held, false));
                }
                catch (Exception e) { Console.WriteLine($"library: undo: {source}/{Path.GetFileName(entryFile)} stays in the trash: {e.Message}"); }
        }
        catch (Exception e) { Console.WriteLine($"library: undo: {source} can't be restored: {e.Message}"); }
        foreach (var r in ready) TestPause("LIASCAPE_TEST_UNDO_HELD", r.Entry.Key); // the folder back, its entry not yet
        var entries = ready.Where(r => r.Held || r.Entry.Raw != null || r.Entry.Meta != null).ToList();
        if (entries.Count > 0)
        {
            bool written = false, compared = false;
            var stay = new Dictionary<string, string>(StringComparer.Ordinal); // the keys that wait in the trash → why
            try
            {
                LibraryStore.UpdateIndex(source, idx =>
                {
                    bool changed = false;
                    foreach (var (e, _, _, held, swapped) in entries)
                    {
                        string old = Path.Combine(sourceDir, e.Key);
                        // its own folder, which an Undo moved here before its entry could be written (below): only the entry is missing
                        bool own = !Directory.Exists(old) && !IsSymlink(old) && !idx.ContainsKey(e.Key) && LibraryStore.KeptEntry(idx, e.Key) == null;
                        if (held && !own && !SameItem(source, e, idx)) { taken.Add((source, e.Key)); stay[e.Key] = "another item has its name now"; continue; }
                        // the same item, but nothing behind it: the trash still has the only files
                        if (held && Directory.Exists(old) && !HasFiles(Path.Combine(target, e.Key))) { stay[e.Key] = "the library's own has no files behind it"; continue; }
                        // …or not all of them: an item with a file missing isn't back
                        if (held && Directory.Exists(old) && !IsSymlink(old) && NotIn(Path.Combine(target, e.Key), old) is { } lacks)
                        { stay[e.Key] = $"the library's own copy lacks {lacks}"; continue; }
                        if (e.Raw == null && e.Meta == null) continue;
                        if (swapped) LibraryStore.DropEntry(idx, e.Key); // the link's
                        LibraryTrash.PutEntry(idx, e.Key, e);
                        changed = true;
                    }
                    compared = true;
                    return changed;
                }, out written);
            }
            catch (Exception e) { Console.WriteLine($"library: undo: {source}/index.json: {e.Message}"); }
            foreach (var r in entries)
            {
                var key = r.Entry.Key;
                bool waits = stay.TryGetValue(key, out var why);
                if (!waits && (r.Entry.Raw != null || r.Entry.Meta != null ? written : compared)) continue;
                Console.WriteLine($"library: undo: {source}/{key} stays in the trash: " + (waits ? why : "its entry couldn't be written to the index"));
                // one that can't go back either is in the library with its entry in the trash: the next Undo writes that
                if (r.Moved)
                    try
                    {
                        string old = Path.Combine(sourceDir, key), live = Path.Combine(target, key);
                        if (r.Swapped) Swap(old, live); else Directory.Move(live, old);
                        LibraryTrash.Stay(r.File, r.Entry, old);
                    }
                    catch (Exception e) { Console.WriteLine($"library: undo: {source}/{key} can't go back to the trash: {e.Message}"); }
                ready.Remove(r);
            }
        }
        foreach (var (e, file, _, _, swapped) in ready)
        {
            back.Add((source, e.Key));
            var old = Path.Combine(sourceDir, e.Key);
            if (swapped) LibraryTrash.DropLink(old);
            if (Directory.Exists(old) || IsSymlink(old)) { Console.WriteLine($"library: undo: {source}/{e.Key} is in the library again; the deleted copy stays in the trash"); continue; }
            try { File.Delete(file); } catch { }
        }
    }

    // The trash has the wallpaper's own files, and the library only a link in its place: Steam's folder, which goes with an
    // unsubscribe, or one that is away. Nobody's files are lost with a link, so the folder takes its place (SwapIn).
    // A folder in the library is never replaced. Guard: scripts/test-trash-view.sh § link in its place
    internal static bool LinkInPlace(string source, TrashedEntry e, string trashed, Dictionary<string, LibMeta> idx) =>
        IsSymlink(LibraryStore.ItemDir((source, e.Key))) && !IsSymlink(trashed) && HasFiles(trashed) && SameItem(source, e, idx);

    // tests only: `<name>=<key>=<ms>` in the environment makes that item's delete or restore wait there (`*`: every item's)
    internal static void TestPause(string name, string key)
    {
        if (Environment.GetEnvironmentVariable(name)?.Split('=') is [var held, var ms] && (held == key || held == "*") && int.TryParse(ms, out var pause))
        {
            Console.WriteLine($"test: {name} {key}"); // the test may act now
            System.Threading.Thread.Sleep(pause);
        }
    }

    // Whether what holds a trashed item's name in the library is that same item, come back meanwhile. local/ and workshop/ name
    // their items by Workshop id, so there the same name is the same item. Every other source names them by title, and an import
    // or a download takes a name the trash freed: only the same source (its path or address) is the same item. One with no entry,
    // or entries that name no source, can't be told: taken for another, or the saved details would go onto a stranger.
    internal static bool SameItem(string source, TrashedEntry e, Dictionary<string, LibMeta> idx)
    {
        if (source is LibraryStore.Local or LibraryStore.Workshop) return true;
        var kept = LibraryStore.KeptEntry(idx, e.Key);
        var live = kept != null ? SourceIn(kept.Raw) : SourceOf(idx.GetValueOrDefault(e.Key));
        return live != null && live == (e.Raw != null ? SourceIn(e.Raw) : SourceOf(e.Meta));
    }

    internal static string? SourceOf(LibMeta? m) => m?.SourceUrl ?? m?.WorkshopId;

    // the same of an entry this build can't read (LibIndex.Unread)
    internal static string? SourceIn(string raw)
    {
        try
        {
            using var doc = JsonDocument.Parse(raw);
            string? Text(string field) => doc.RootElement.ValueKind == JsonValueKind.Object && doc.RootElement.TryGetProperty(field, out var v)
                && v.ValueKind == JsonValueKind.String ? v.GetString() : null;
            return Text("sourceUrl") ?? Text("workshopId");
        }
        catch (JsonException) { return null; }
    }

    // false for a link whose target is gone, and for a folder whose file is one (a linked import's)
    private static bool HasFiles(string dir)
    {
        try
        {
            var files = Directory.GetFiles(dir);
            return files.Length > 0 && files.All(f => new FileInfo(f).ResolveLinkTarget(returnFinalTarget: true) is not { Exists: false });
        }
        catch { return false; }
    }

    // The first file of a trashed folder that `dir` hasn't (by its path in the folder and its size; one that can't be read on
    // either side counts as missing), null when it has them all. A link in the trashed folder holds no file of its own.
    // Guard: scripts/test-item-actions.sh § sub-folder
    private static string? NotIn(string dir, string trashed)
    {
        static long Size(string path)
        {
            if (!File.Exists(path)) return -1;
            var f = new FileInfo(path);
            if (f.ResolveLinkTarget(returnFinalTarget: true) is FileInfo real) f = real;
            return f.Exists && (f.Length == 0 || Liascape.Web.ApiSecurity.ReadHead(path, 1) != null) ? f.Length : -1; // (File.Exists says yes to a dead link)
        }
        try
        {
            var all = new EnumerationOptions { RecurseSubdirectories = true, IgnoreInaccessible = false, AttributesToSkip = FileAttributes.ReparsePoint };
            foreach (var file in Directory.EnumerateFiles(trashed, "*", all))
            {
                var rel = Path.GetRelativePath(trashed, file);
                if (Size(file) is var size && (size < 0 || Size(Path.Combine(dir, rel)) != size)) return rel;
            }
            return null;
        }
        catch (Exception e) { return $"files that can't be compared ({e.Message})"; }
    }

    public static void PurgeBatch(string batchDir) { try { Directory.Delete(batchDir, recursive: true); } catch { } }

    // Deletes every batch for good. Nothing calls it: when the trash is emptied is an open decision (docs/TODO.md § Backend
    // structure). Until then a batch no Undo took back stays on disk, and so does staging a crash cut short.
    public static void CleanTrash()
    {
        if (!Directory.Exists(TrashPath)) return;
        foreach (var dir in Directory.GetDirectories(TrashPath)) PurgeBatch(dir);
    }

    public static void Delete(LibraryItem item)
    {
        if (LibraryStore.Locate(item.VideoPath) is not { } loc) return;
        // the item's folder, as in TrashOne. A `local/<id>` or an imported folder may be a link into the user's own folder:
        // it is unlinked, what it points to never touched. Guard: scripts/test-item-actions.sh § sub-folder
        // Under the index lock, so the entry it drops is this item's, never that of one imported the moment its folder was gone.
        string? left = null;
        if (!LibraryStore.UpdateIndex(loc.Source, idx =>
        {
            left = TakeAway(LibraryStore.ItemDir(loc));
            TestPause("LIASCAPE_TEST_ENTRY_LEFT", loc.Key);
            return LibraryStore.DropEntry(idx, loc.Key);
        })) throw new IOException($"its library index ({loc.Source}/index.json) can't be read: nothing deleted");
        if (left != null) TryDeleteDir(left);
        ForgetCrashedKept(item.VideoPath);
    }

    // An item's folder out of the library for good, in one step: a link is unlinked, a folder becomes staging, which the caller
    // deletes (→ its path) and the next start clears when the app dies first (ImportService.LeftStages). Deleted in place, a kill
    // would leave half a folder, which a download or an import of the same item takes for the item. So a cut leaves the item
    // whole, or its entry alone, which keeps nothing out (LibraryStore.Held). A library folder on another drive than the trash
    // has its items deleted in place. Guard: scripts/test-folder-import.sh § entry left
    private static string? TakeAway(string dir)
    {
        if (!IsSymlink(dir) && Directory.Exists(dir))
            try
            {
                string aside = Path.Combine(Directory.CreateDirectory(TrashPath).FullName, $"gone-{Guid.NewGuid():N}");
                Directory.Move(dir, aside);
                return aside;
            }
            catch (Exception e) when (e is IOException or UnauthorizedAccessException) { }
        TryDeleteDir(dir);
        return null;
    }

    // The library's link to a file that is gone (a watched folder's), for good → whether it went. Judged where it is removed,
    // under the index lock that every restore and Undo moves its folder in: by now a folder with the wallpaper's own files may
    // have the name, and that one stays with its entry. Guard: scripts/test-folder-import.sh § watch "a link whose place"
    public static bool DeleteLink(LibraryItem item)
    {
        if (LibraryStore.Locate(item.VideoPath) is not { } loc) return false;
        var dir = LibraryStore.ItemDir(loc);
        bool gone = false;
        string? left = null;
        TestPause("LIASCAPE_TEST_LINK_GONE", loc.Key);
        if (!LibraryStore.UpdateIndex(loc.Source, idx =>
        {
            if (LibraryTrash.There(dir))
            {
                if (!IsSymlink(dir) && LinkedFile(dir, loc.Key) == null)
                {
                    Console.WriteLine($"library: {loc.Source}/{loc.Key} stays: it has files of its own by now");
                    return false;
                }
                left = TakeAway(dir);
                if (LibraryTrash.There(dir)) return false;
            }
            gone = true;
            TestPause("LIASCAPE_TEST_ENTRY_LEFT", loc.Key);
            return LibraryStore.DropEntry(idx, loc.Key);
        })) throw new IOException($"its library index ({loc.Source}/index.json) can't be read: nothing removed");
        if (left != null) TryDeleteDir(left);
        if (gone) ForgetCrashedKept(item.VideoPath);
        return gone;
    }

    // the media file of an imported item's own folder when it is a link to its source, else null
    internal static string? LinkedFile(string dir, string key)
    {
        // not the thumbnail; a linked still (<key>.still.jpg) is the media
        try { return Directory.GetFiles(dir, key + ".*").FirstOrDefault(f => IsSymlink(f) && Path.GetFileName(f) != key + ".jpg"); }
        catch { return null; }
    }

    // Every item of every source, for good → the sources it cleared. The items go before their entries, so a clear cut short
    // loses no entry of an item still there. A source whose folder isn't there, or holds nothing (the mount point of a drive
    // that is away), isn't cleared and gets no index: its items are away, not deleted (LibraryStore.Removed).
    // Guard: scripts/test-item-actions.sh § clear library, after a restart
    public static HashSet<string> DeleteAll()
    {
        var cleared = new HashSet<string>();
        foreach (var source in LibraryStore.Sources)
        {
            var d = LibraryStore.SourceDir(source);
            try
            {
                if (!Directory.Exists(d)) continue;
                var entries = Directory.GetFileSystemEntries(d);
                if (!entries.Any(e => Path.GetFileName(e) != "index.json.lock")) continue;
                if (IsSymlink(d)) File.Delete(d); // the user's own folder, linked: unlinked, its files left alone
                else
                    foreach (var e in entries.Where(e => !LibraryStore.IsIndexFile(e)))
                        if (Directory.Exists(e)) { if (TakeAway(e) is { } left) TryDeleteDir(left); }
                        else try { File.Delete(e); } catch { } // a link whose target is gone too
                LibraryStore.ClearIndex(source);
                cleared.Add(source);
            }
            catch (Exception e) { Console.WriteLine($"library: clear: {source}: {e.Message}"); }
        }
        return cleared;
    }

    // ---------- helpers (preserved) ----------
    private static IEnumerable<string> SafeDirs(string dir)
    { try { return Directory.GetDirectories(dir); } catch { return Array.Empty<string>(); } }
    private static IEnumerable<string> SafeFiles(string dir, string pat)
    { try { return Directory.GetFiles(dir, pat); } catch { return Array.Empty<string>(); } }
    // A link is unlinked (File.Delete never follows one), never deleted through: a library folder that links to the user's
    // own folder (local/<id>, an imported Wallpaper Engine folder) must leave every file there. Guard:
    // scripts/test-folder-import.sh § delete
    internal static void TryDeleteDir(string dir)
    {
        try { if (IsSymlink(dir)) File.Delete(dir); else Directory.Delete(dir, recursive: true); } catch { }
    }

    // Makes `dir` only when nothing has its name yet (mkdir: one step, never through a link, one whose target is gone included);
    // false when something has. Directory.CreateDirectory is content with a link to the user's own folder that took the name
    // just before, and what follows is then written into that folder.
    // Guard: scraper-selftest "a name taken meanwhile: …"
    internal static bool MakeNewDir(string dir)
    {
        BeforeNewDir?.Invoke(dir);
        if (mkdir(dir, 0x1FF) == 0) return true; // 0777, less the umask
        int why = System.Runtime.InteropServices.Marshal.GetLastPInvokeError();
        if (why == 17) return false; // EEXIST
        throw new IOException($"couldn't make {dir}: {System.Runtime.InteropServices.Marshal.GetPInvokeErrorMessage(why)}");
    }
    [System.Runtime.InteropServices.DllImport("libc", SetLastError = true)]
    private static extern int mkdir([System.Runtime.InteropServices.MarshalAs(System.Runtime.InteropServices.UnmanagedType.LPUTF8Str)] string path, uint mode);
    internal static Action<string>? BeforeNewDir;   // tests only: what takes a name right before its folder is made

    // Moves a folder, or a link as a link, to a name only when nothing has it: one step (renameat2's NOREPLACE), so whatever takes
    // the name a moment before is never written over (a plain rename replaces a link or an empty folder). false when something has it.
    // Guard: scripts/test-trash-view.sh § between
    internal static bool MoveNew(string from, string to)
    {
        int why;
        try
        {
            if (renameat2(AtFdCwd, from, AtFdCwd, to, RenameNoReplace) == 0) return true;
            why = System.Runtime.InteropServices.Marshal.GetLastPInvokeError();
        }
        catch (EntryPointNotFoundException) { why = Enosys; }
        if (why == Eexist) return false;
        // a file system (or a libc) without NOREPLACE: the name is made first, which fails when something has it
        if (why is not (Einval or Enosys)) throw Refused(why);
        if (new DirectoryInfo(from).LinkTarget is { } target)
        {
            try { File.CreateSymbolicLink(to, target); }
            catch (IOException) when (Directory.Exists(to) || File.Exists(to) || IsSymlink(to)) { return false; }
            File.Delete(from);
            return true;
        }
        if (!MakeNewDir(to)) return false;
        if (rename(from, to) == 0) return true; // over our own folder, only while it is empty
        why = System.Runtime.InteropServices.Marshal.GetLastPInvokeError();
        try { Directory.Delete(to); } catch { } // empty: still ours
        return why is Eexist or Enotempty ? false : throw Refused(why);

        IOException Refused(int errno) => new($"couldn't move {from} to {to}: {System.Runtime.InteropServices.Marshal.GetPInvokeErrorMessage(errno)}");
    }
    // A trashed folder into the library where a link stands, which is in the trash after it, for the caller to unlink once the
    // entry is written. Throws with both where they were. What took the link's place meanwhile (a download) goes back there.
    internal static void SwapIn(string trashed, string there)
    {
        Swap(trashed, there);
        if (IsSymlink(trashed)) return;
        Swap(trashed, there);
        throw new IOException("its name was taken meanwhile");
    }

    // The two change places: one step where the file system can (renameat2's EXCHANGE). Else the link waits beside the folder's
    // record (LibraryTrash.Aside) while the folder moves, and a kill in between is ended by LibraryTrash.Mend.
    internal static void Swap(string trashed, string there)
    {
        int why = Einval;
        try
        {
            if (Environment.GetEnvironmentVariable("LIASCAPE_TEST_NO_EXCHANGE") == null) // tests only
            {
                if (renameat2(AtFdCwd, trashed, AtFdCwd, there, RenameExchange) == 0) return;
                why = System.Runtime.InteropServices.Marshal.GetLastPInvokeError();
            }
        }
        catch (EntryPointNotFoundException) { }
        if (why is not (Einval or Enosys))
            throw new IOException($"couldn't swap {trashed} and {there}: {System.Runtime.InteropServices.Marshal.GetPInvokeErrorMessage(why)}");
        var (link, folder) = IsSymlink(there) ? (there, trashed) : (trashed, there);
        if (!IsSymlink(link)) throw new IOException($"neither {trashed} nor {there} is a link");
        string aside = LibraryTrash.Aside(trashed), key = Path.GetFileName(trashed);
        Step(link, aside);
        TestPause("LIASCAPE_TEST_SWAP_LINK_AWAY", key);
        try { Step(folder, link); }
        catch { Step(aside, link); throw; }
        TestPause("LIASCAPE_TEST_SWAP_FOLDER_MOVED", key);
        try { Step(aside, folder); }
        catch (IOException e) { Console.WriteLine($"library: {key}: {e.Message}"); } // the folder is where it should be; Mend sees to the link

        static void Step(string from, string to) { if (!MoveNew(from, to)) throw new IOException($"{to} was taken meanwhile"); }
    }

    // a new link over an old one, in one step
    internal static void ReplaceLink(string from, string over)
    {
        if (rename(from, over) != 0) throw new IOException(System.Runtime.InteropServices.Marshal.GetPInvokeErrorMessage(System.Runtime.InteropServices.Marshal.GetLastPInvokeError()));
    }
    private const int AtFdCwd = -100, Eexist = 17, Einval = 22, Enosys = 38, Enotempty = 39;
    private const uint RenameNoReplace = 1, RenameExchange = 2;
    [System.Runtime.InteropServices.DllImport("libc", SetLastError = true)]
    private static extern int renameat2(int fromDir, [System.Runtime.InteropServices.MarshalAs(System.Runtime.InteropServices.UnmanagedType.LPUTF8Str)] string from,
        int toDir, [System.Runtime.InteropServices.MarshalAs(System.Runtime.InteropServices.UnmanagedType.LPUTF8Str)] string to, uint flags);

    // The folder a failed download or import made (MakeNewDir) goes; a link by its name now is someone else's and stays.
    internal static void DropNewDir(string dir) { if (!IsSymlink(dir)) TryDeleteDir(dir); }

    internal static bool IsSymlink(string path)
    { try { return new FileInfo(path).LinkTarget != null || new DirectoryInfo(path).LinkTarget != null; } catch { return false; } }

    // A title as one file name: what a file name can't hold left out. "" when nothing usable is left, "." and ".." too
    // (each names a folder already there, the parent's own or its parent), so every caller's fallback name takes over.
    // Guard: scraper-selftest "download: a title that is no file name", "download: a title of .."
    public static string SanitizeName(string name)
    {
        var invalid = Path.GetInvalidFileNameChars();
        string clean = new string((name ?? "").Where(c => !invalid.Contains(c)).ToArray()).Trim();
        return clean is "." or ".." ? "" : clean;
    }

    // An item's folder name from its title, the n-th try at a free one ("Rain", "Rain (1)", …); `fallback` when the title leaves
    // none. Its files are named <key><suffix>, so a title too long for that is cut at a whole character, with room for the
    // longest suffix and the " (n)"; one that fits stays as it is. No file of an item gets a suffix longer than LongestSuffix.
    // Guard: scripts/test-folder-import.sh § long names, scripts/test-item-actions.sh § browse download "a long title"
    internal static string ItemName(string title, string fallback, int n)
    {
        string name = SanitizeName(title) is { Length: > 0 } s ? s : fallback, more = n == 0 ? "" : $" ({n})";
        int room = FileNameBytes - LongestSuffix.Length - more.Length;
        if (System.Text.Encoding.UTF8.GetByteCount(name) <= room) return name + more;
        int bytes = 0, end = 0;
        while (end < name.Length)
        {
            int next = System.Globalization.StringInfo.GetNextTextElementLength(name, end);
            if ((bytes += System.Text.Encoding.UTF8.GetByteCount(name.AsSpan(end, next))) > room) break;
            end += next;
        }
        return (name[..end].TrimEnd() is { Length: > 0 } cut ? cut : fallback) + more;
    }
    private const int FileNameBytes = 255;                  // the most a Linux file name holds (NAME_MAX)
    private const string LongestSuffix = ".still.jpeg";     // StillName; a trashed item's ".meta.json" is one shorter

    // Extracts the numeric workshop item ID from a Steam community URL (?id=NNN / &id=NNN).
    public static string? ExtractSteamWorkshopId(string url)
    {
        int idx = url.IndexOf("?id=", StringComparison.Ordinal);
        if (idx < 0) idx = url.IndexOf("&id=", StringComparison.Ordinal);
        if (idx < 0) return null;
        int start = idx + 4, end = start;
        while (end < url.Length && char.IsDigit(url[end])) end++;
        var c = url.Substring(start, end - start);
        return c.Length >= 8 && long.TryParse(c, out _) ? c : null;
    }
}
