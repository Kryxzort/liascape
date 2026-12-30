using System;
using System.Collections.Generic;
using System.IO;
using System.Linq;
using System.Reflection;
using System.Text.Json;
using Liascape.Models;

namespace Liascape.Helpers;

public static class SettingsService
{
    private static string ConfigPath => Path.Combine(AppDirs.Config, "settings.json");

    // Every request, the adapter and the CLI read this file while another of them writes it. Defaults read mid-write would
    // be applied live and saved back over everything by the next writer (`/settings`' `prev` = the defaults), so a save
    // is atomic and a read retries a file that doesn't parse (AtomicFile; a writer that isn't this code); a file still
    // unreadable, or none, reads as the defaults (a save sets it aside first: KeepDamaged). Guard: the UI matrix's race:settingsSaveLoad.
    public static AppSettings Load()
    {
        try { return AtomicFile.ReadJson<AppSettings>(ConfigPath) ?? new AppSettings(); }
        catch { return new AppSettings(); }
    }

    // private: every write is a field-level Update or Patch (a whole copy loaded earlier reverts what changed since)
    private static void Save(AppSettings settings)
    {
        // the caller's copy too: Patch's `Cur` drives the live apply, so the playing rotation gets the stored maximum
        settings.NormalizeRotation();
        KeepDamaged();
        // atomic + 0600 from its creation (.claude/rules/backend/api.md § Security)
        AtomicFile.WritePrivate(ConfigPath, JsonSerializer.Serialize(settings, new JsonSerializerOptions { WriteIndented = true }));
    }

    public static string FilePath => ConfigPath;

    // Before a save (under the locks): a file that can't be read as the settings (a hand edit's typo, one a power cut left
    // empty) is set aside whole as settings.json.bad-<time>, never written over with the defaults Load gave for it: it holds
    // every setting, the last session and the watched folders. One that can't be set aside either refuses the save.
    // Guard: scripts/test-cross-process.sh § damaged settings
    private static void KeepDamaged()
    {
        if (Damaged() is not { } why) return;
        var aside = $"{ConfigPath}.bad-{DateTime.UtcNow:yyyyMMdd'T'HHmmss'Z'}";
        for (int n = 2; File.Exists(aside); n++) aside = $"{ConfigPath}.bad-{DateTime.UtcNow:yyyyMMdd'T'HHmmss'Z'}-{n}";
        try { File.Move(ConfigPath, aside); }
        catch (Exception e) when (e is IOException or UnauthorizedAccessException)
        { throw new IOException($"settings.json can't be read ({why}) and couldn't be set aside ({e.Message}): nothing saved", e); }
        Console.Error.WriteLine($"settings: settings.json can't be read ({why}); set aside as {Path.GetFileName(aside)}, and fresh settings started");
    }

    // why the settings file there is can't be read, null when it can or there is none
    private static string? Damaged()
    {
        try { return AtomicFile.ReadJson<AppSettings>(ConfigPath) == null && File.Exists(ConfigPath) ? "it holds no settings" : null; }
        catch (Exception e) { return e.Message; }
    }

    // What Settings' feature summary says about a damaged settings file (FeatureHealth), null when there is none: the file
    // itself until the next save, and the ones set aside until the user deletes them.
    public static string? DamageReason()
    {
        var why = new List<string>();
        if (Damaged() is { } now) why.Add($"settings.json can't be read ({now}), so the default settings are in use: the next change sets the file aside");
        var aside = new List<string>();
        try { aside.AddRange(Directory.EnumerateFiles(AppDirs.Config, "settings.json.bad-*").Select(f => Path.GetFileName(f)).Order(StringComparer.Ordinal)); }
        catch { } // no folder yet: nothing set aside
        if (aside.Count > 0) why.Add($"a settings.json that couldn't be read was set aside as {string.Join(", ", aside)} and fresh settings started: "
            + "fix it and put it back as settings.json (with Liascape closed) to get your settings back, or delete it");
        return why.Count == 0 ? null : string.Join(". ", why);
    }

    // POST /settings has PATCH semantics. Bound as the whole AppSettings, a partial body
    // ({"Volume": 50} from an agent) would reset every field it left out to its C# default —
    // the theme and the rotation among them. The API's own binding options
    // (web defaults: camelCase or PascalCase keys, numbers in strings) bind each key it does have.
    private static readonly JsonSerializerOptions WebJson = new(JsonSerializerDefaults.Web);
    private static readonly Dictionary<string, PropertyInfo> Fields = typeof(AppSettings)
        .GetProperties(BindingFlags.Public | BindingFlags.Instance)
        .Where(p => p.CanRead && p.CanWrite && p.GetIndexParameters().Length == 0)
        .ToDictionary(p => p.Name, StringComparer.OrdinalIgnoreCase);
    private static readonly object PatchLock = new();

    // A read-modify-write of the saved settings (a keybind's volume, a switch's LastSession, the Steam sign-in)
    // under the same locks as POST /settings: a load → save outside them lost whichever of the two landed first —
    // /apply saved the whole copy it loaded BEFORE its switch, reverting a /settings change made meanwhile. Set
    // only the fields you own in `mutate`; never Save a copy loaded earlier.
    public static AppSettings Update(Action<AppSettings> mutate)
    {
        lock (PatchLock)
        {
            using var _ = FileLock.Hold(ConfigPath); // and every other liascape process (the CLI)
            var s = Load();
            mutate(s);
            Save(s);
            return s;
        }
    }

    // `saved` with the fields `body` has laid over it; every field the body leaves out keeps its saved
    // value. The body is bound exactly like the old whole-body binding (same deserializer + options: the
    // setters' clamps, a bad value throws JsonException) and only the keys it HAS are copied over — so the
    // UI's whole copy still gives exactly what it gave before. A value replaces its field as a unit: an array
    // (GlobalTransitionEffectIds, PreviewOnHover) is the whole new list, never merged by element; an object
    // (LastSession) the whole new object. An explicit null sets null (on a value-type field it's a bad
    // value). Unknown keys are ignored, as before (e.g. the removed LweSilent). `saved` is never touched.
    public static AppSettings Merge(AppSettings saved, JsonElement body)
    {
        if (body.ValueKind != JsonValueKind.Object) throw new JsonException("the settings body must be a JSON object");
        var posted = body.Deserialize<AppSettings>(WebJson)!;
        var merged = JsonSerializer.Deserialize<AppSettings>(JsonSerializer.Serialize(saved))!; // a deep copy
        foreach (var key in body.EnumerateObject())
            if (Fields.TryGetValue(key.Name, out var f)) f.SetValue(merged, f.GetValue(posted));
        return merged;
    }

    // POST /settings: load → Merge the body over it → save. The fields the backend owns keep their saved
    // values whatever the body says: the UI caches the whole AppSettings at load and re-POSTs it on every
    // change, and its copy of LastSession (apply/random/next write it) and the Steam sign-in (QR sign-in /
    // sign-out write the tokens AND SteamId — a stale SteamId 0 left a signed-in account with no cookie)
    // is stale — they're never edited through the form. One poster at a time, so parallel partial bodies
    // all land (each merges over the previous one's save, not over the same load). `prev` = what was saved.
    public static (AppSettings Prev, AppSettings Cur) Patch(JsonElement body)
    {
        lock (PatchLock)
        {
            using var _ = FileLock.Hold(ConfigPath);
            var prev = Load();
            var s = Merge(prev, body);
            s.LastSession = prev.LastSession;
            s.SteamId = prev.SteamId;
            s.SteamAccountName = prev.SteamAccountName;
            s.SteamSignInRejected = prev.SteamSignInRejected;
            s.WatchedFolders = prev.WatchedFolders; // /library/watched edits it (Web/FolderWatch.cs)
            Save(s);
            return (prev, s);
        }
    }
}
