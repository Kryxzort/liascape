using System;
using System.Collections.Generic;
using System.Globalization;
using System.IO;
using System.Linq;
using System.Net;
using System.Text;
using System.Text.Json;
using System.Text.Json.Nodes;
using System.Text.RegularExpressions;

namespace Liascape.Helpers;

// A Wallpaper Engine scene's user properties (`project.json` → `general.properties`) — what the item
// settings modal edits. `.claude/rules/backend/library.md` § Scene properties.
//
// Values are kept in WE's own encoding (what `project.json` uses):
// bool → true/false, slider → a number, color → "r g b" (0–1 floats), combo → the option's key (a string; a
// numeric key as LWE parses it — `std::to_string(value.get<int>())`), textinput → a string. The player gets
// `ToPlayer` of them (a colour as [r, g, b], what `wp_project_property_set_color_by_name` takes).
//
// Types (the corpus: 96 SFW scenes, 2070 properties): slider, bool, color, combo, textinput are editable;
// text (and a missing / "Text" type — HTML labels) and group are labels; scenetexture takes a file the user picks
// (`SceneFiles`: a picture, or a video where the scene takes one); file / directory are a web wallpaper's and usershortcut
// is a Windows app launcher — listed as not editable. `condition`
// (a JS expression over `<name>.value`) decides visibility, evaluated like WE's JS (loose ==, truthiness).
//
// A preset (.claude/rules/backend/library.md § Presets) has its base scene's properties with the preset's values as their
// defaults (`WithPreset`); the card's own overrides layer on top. Everything below then works on its path unchanged.
public sealed record SceneProp
{
    public string Name { get; init; } = "";
    public string Type { get; init; } = "";      // lowercased; "text" for an untyped/"Text" label
    public string Label { get; init; } = "";     // HTML stripped, `ui_*` keys humanised
    public double Order { get; init; }
    public string? Condition { get; init; }
    public bool Editable { get; init; }
    public string? Unsupported { get; init; }    // why an input-ish type can't be edited here
    public JsonNode? Default { get; init; }      // WE encoding; null for labels; a preset's value when it set one
    // the base scene's own default (what LWE loads by itself): = Default, except on a preset's property
    public JsonNode? SceneDefault { get => _sceneDefault ?? Default; init => _sceneDefault = value; }
    private readonly JsonNode? _sceneDefault;
    public double? Min { get; init; }
    public double? Max { get; init; }
    public double? Step { get; init; }
    public bool Fraction { get; init; } = true;
    public int? Precision { get; init; }
    public List<SceneComboOption>? Options { get; init; }
    // a scenetexture whose Default is a preset's own image or video (`WithPreset`: confined to the preset's folder):
    // the only file path PlayerMap ever sends; a scene's own default naming a file is never sent
    [System.Text.Json.Serialization.JsonIgnore] public bool PresetImage { get; init; }
    // a scenetexture of a scene whose `general.supportsvideo` is true: a picked video plays in it (Wallpaper Engine's own
    // picker offers videos only there)
    [System.Text.Json.Serialization.JsonIgnore] public bool TakesVideo { get; init; }
}

public sealed record SceneComboOption(string Label, string Value);

public static class SceneProperties
{
    public static readonly string[] EditableTypes = ["bool", "slider", "color", "combo", "textinput"];
    public const int MaxText = 4096;

    // ---- parsing -----------------------------------------------------------------------------------

    // `project.json` of a scene item folder (a `local/<id>` symlink resolves). Cached by (path, mtime, size).
    private static readonly Dictionary<string, (DateTime Mtime, long Size, List<SceneProp> Props)> _cache = new();
    private static readonly object _cacheLock = new();

    // An item folder's properties: a scene's own; a preset's = its base scene's with the preset's values (`ForPreset`).
    public static List<SceneProp> ForItem(string sceneDir)
    {
        if (Presets.Read(sceneDir) is { } preset) return ForPreset(sceneDir, preset);
        var file = Path.Combine(sceneDir, "project.json");
        FileInfo fi;
        try { fi = new FileInfo(file); if (!fi.Exists) return []; } catch { return []; }
        lock (_cacheLock)
            if (_cache.TryGetValue(file, out var c) && c.Mtime == fi.LastWriteTimeUtc && c.Size == fi.Length) return c.Props;
        List<SceneProp> props;
        try { props = Parse(File.ReadAllText(file)); } catch { props = []; }
        lock (_cacheLock) _cache[file] = (fi.LastWriteTimeUtc, fi.Length, props);
        return props;
    }

    // preset project.json → its state, its base's project.json (path + state) when merged, and the merge
    private static readonly Dictionary<string, (DateTime Mtime, long Size, string BaseFile, DateTime BaseMtime, long BaseSize,
        List<SceneProp> Props)> _presetCache = new();

    // The base is resolved at every ask (`Presets.LoadDirOf`: by Workshop id, never a kept path — the base comes and goes
    // and changes form at its path); only the merge is cached, on both files' mtime + size. A preset that can't play
    // (no base, a base that isn't a scene) has none: nothing to edit, a tweak is refused.
    // Guard: scripts/test-presets.sh § 2 layered properties
    private static List<SceneProp> ForPreset(string presetDir, PresetFile preset)
    {
        if (Presets.LoadDirOf(presetDir) is not { } baseDir) return [];
        string file = Path.Combine(presetDir, "project.json"), baseFile = Path.Combine(baseDir, "project.json");
        FileInfo fi, bfi;
        try { fi = new FileInfo(file); bfi = new FileInfo(baseFile); if (!fi.Exists || !bfi.Exists) return []; } catch { return []; }
        lock (_cacheLock)
            if (_presetCache.TryGetValue(file, out var c) && c.Mtime == fi.LastWriteTimeUtc && c.Size == fi.Length
                && c.BaseFile == baseFile && c.BaseMtime == bfi.LastWriteTimeUtc && c.BaseSize == bfi.Length)
                return c.Props;
        var props = WithPreset(ForItem(baseDir), preset.Values, presetDir);
        lock (_cacheLock) _presetCache[file] = (fi.LastWriteTimeUtc, fi.Length, baseFile, bfi.LastWriteTimeUtc, bfi.Length, props);
        return props;
    }

    // A preset's values over its base scene's properties (pure but for `PresetImage`'s file checks). An editable
    // property the preset names takes the preset's value as its Default (SceneDefault keeps the scene's), when the
    // value has the JSON type WE saves that property type in and `Coerce` accepts it (a slider clamped to its range). A
    // scenetexture takes the preset's own image or video (`PresetImage` in `presetDir`) as an absolute path. Each other
    // value drops alone and the base's default stays: a name the base no longer has, WE's own settings (`_d0`,
    // `alignment*`, `rate`, `wec_*`), a property whose type changed, a combo option gone. The list is the base's, in
    // its order; `sceneProps` (ForItem's cached copy, the base card's too) is never changed.
    // Guard: player-selftest PresetLayerAssertions, PresetImageAssertions
    public static List<SceneProp> WithPreset(IReadOnlyList<SceneProp> sceneProps, IReadOnlyDictionary<string, JsonElement> presetValues,
        string? presetDir = null)
    {
        var list = new List<SceneProp>(sceneProps.Count);
        foreach (var p in sceneProps)
        {
            if (!presetValues.TryGetValue(p.Name, out var v)) list.Add(p);
            else if (p.Editable && SavedAs(p, v) && Coerce(p, v) is ({ } c, null)) list.Add(p with { Default = c, SceneDefault = p.SceneDefault });
            else if (p.Type == "scenetexture" && presetDir != null && PresetImage(presetDir, v) is { } image)
                list.Add(p with { Default = JsonValue.Create(image), SceneDefault = p.SceneDefault, PresetImage = true });
            else list.Add(p);
        }
        return list;
    }

    // What the LWE core loads into a slot when a scenetexture is set to a file: an image (stb_image; an animated GIF
    // plays through FFmpeg's GIF demuxer, looped at its frames' delays) or a video (FFmpeg, streamed from the file,
    // looped on the scene's clock, silent as WE's video textures are). Keep both lists equal to the core's
    // (RenderContext.cpp `imageFileFormat`, `isVideoFile`).
    private static readonly string[] ImageExtensions = [".png", ".jpg", ".jpeg", ".bmp", ".tga", ".gif"];
    private static readonly string[] VideoExtensions = [".mp4", ".m4v", ".webm", ".mkv", ".mov"];

    // A preset's scenetexture value (`files/<name>`, WE's path relative to the PRESET folder, never the base's) → the
    // image's or video's real absolute path, or null. The value comes from someone else's Workshop item and the path
    // goes to the core as a file to read, so only a relative '/' path with no `..` naming an existing image or video
    // file whose real path (links resolved) stays inside the preset's real folder is taken; anything else keeps the
    // base's own texture. Its size is the core's to cap (an image's bytes and pixels, a video's side and pixels: the
    // core streams a video, and a preset's runs to hundreds of MiB).
    // Guard: player-selftest PresetImageAssertions, scripts/test-presets.sh § 2 preset images, preset videos
    internal static string? PresetImage(string presetDir, JsonElement v) => PresetImage(presetDir, v, out _);

    // …and why one isn't taken (null for "" — the preset keeps the base's texture on purpose): the adapter's log line
    // (`DroppedPresetImages`). Guard: player-selftest PresetImageAssertions "why"
    internal static string? PresetImage(string presetDir, JsonElement v, out string? why)
    {
        why = null;
        if (v.ValueKind != JsonValueKind.String) { why = "not a file name"; return null; }
        if (v.GetString() is not { Length: > 0 } rel) return null;
        why = "outside the preset's folder";
        if (rel[0] == '/' || rel.Contains('\\') || rel.Contains('\0') || rel.Split('/').Contains("..")) return null;
        why = "not an image or a video";
        var ext = Path.GetExtension(rel).ToLowerInvariant();
        if (!ImageExtensions.Contains(ext) && !VideoExtensions.Contains(ext)) return null;
        why = "missing";
        if (Liascape.Web.ApiSecurity.RealPath(presetDir) is not { } root
            || Liascape.Web.ApiSecurity.RealPath(Path.Combine(presetDir, rel)) is not { } file) return null;
        why = "outside the preset's folder";
        if (!file.StartsWith(root.TrimEnd('/') + "/", StringComparison.Ordinal)) return null;
        why = "not a file";
        if (!File.Exists(file)) return null;
        why = null;
        return file;
    }

    // A playable preset's image / video values its base's slots won't show (each slot keeps the base's own texture),
    // with why: the adapter logs them when the preset plays — the rest of the preset still plays, so it isn't greyed
    // out.
    // Guard: adapter IT § presets "a preset image that doesn't load is in the adapter log"
    public static List<(string Name, string Value, string Why)> DroppedPresetImages(string presetDir)
    {
        var dropped = new List<(string, string, string)>();
        if (Presets.Read(presetDir) is not { } preset || Presets.LoadDirOf(presetDir) is not { } baseDir) return dropped;
        foreach (var p in ForItem(baseDir))
            if (p.Type == "scenetexture" && preset.Values.TryGetValue(p.Name, out var v) && PresetImage(presetDir, v, out var why) == null
                && why != null)
                dropped.Add((p.Name, v.ValueKind == JsonValueKind.String ? v.GetString()! : v.GetRawText(), why));
        return dropped;
    }

    // The JSON type WE saves a property type's value in (library.md § Presets): a bool as true/false or 0/1. `Coerce` alone
    // also reads any number as a bool or a numeric string as a slider (what the UI may send); in a saved preset that means
    // the type changed.
    private static bool SavedAs(SceneProp p, JsonElement v) => p.Type switch
    {
        "bool" => v.ValueKind is JsonValueKind.True or JsonValueKind.False
            || (v.ValueKind == JsonValueKind.Number && v.TryGetDouble(out var b) && b is 0 or 1),
        "slider" => v.ValueKind == JsonValueKind.Number,
        "color" or "textinput" => v.ValueKind == JsonValueKind.String,
        "combo" => v.ValueKind is JsonValueKind.String or JsonValueKind.Number,
        _ => false,
    };

    public static SceneProp? Find(string sceneDir, string name) => ForItem(sceneDir).FirstOrDefault(p => p.Name == name);

    // `project.json` text → its properties in display order (WE's `order`, then `index`, then file order).
    // Anything malformed is skipped, never thrown: a scene's own file must not break its settings modal.
    public static List<SceneProp> Parse(string json)
    {
        JsonNode? root;
        try { root = JsonNode.Parse(json.TrimStart('﻿'), documentOptions: new JsonDocumentOptions { AllowTrailingCommas = true, CommentHandling = JsonCommentHandling.Skip }); }
        catch { return []; }
        if (root?["general"]?["properties"] is not JsonObject props) return [];
        bool video = root["general"]?["supportsvideo"] is JsonNode sv && Truthy(sv);
        var list = new List<(SceneProp P, int Pos)>();
        int pos = 0;
        foreach (var (name, node) in props)
        {
            pos++;
            if (node is not JsonObject o || string.IsNullOrEmpty(name)) continue;
            try { if (ParseOne(name, o, pos, video) is { } p) list.Add((p, pos)); } catch { }
        }
        return list.OrderBy(x => x.P.Order).ThenBy(x => x.Pos).Select(x => x.P).ToList();
    }

    private static SceneProp? ParseOne(string name, JsonObject o, int pos, bool video)
    {
        string rawType = Str(o["type"]) ?? "";
        string type = rawType.Trim().ToLowerInvariant();
        if (type == "") type = "text"; // untyped = a label (LWE: a group); the corpus has 40, all HTML text
        double order = Num(o["order"]) ?? Num(o["index"]) ?? 1e6 + pos;
        string? cond = Str(o["condition"]) is { } c && c.Trim().Length > 0 ? c.Trim() : null;
        string label = CleanLabel(Str(o["text"]), type is "text" or "group" ? "" : name);
        var v = o["value"];
        switch (type)
        {
            case "bool":
                return new SceneProp { Name = name, Type = type, Label = label, Order = order, Condition = cond, Editable = true,
                    Default = JsonValue.Create(Truthy(v)) };
            case "slider":
            {
                double? min = Num(o["min"]), max = Num(o["max"]), step = Num(o["step"]);
                bool fraction = o["fraction"] is JsonNode f ? Truthy(f) : true;
                int? precision = Num(o["precision"]) is double pr ? (int)Math.Clamp(pr, 0, 8) : null;
                double val = Num(v) ?? min ?? 0;
                // a default outside its own range (corpus: 0.4 with min 0.5) widens the range, so the slider can
                // show it and a reset round-trips
                if (min is double lo0 && max is double hi0 && hi0 > lo0) { min = Math.Min(lo0, val); max = Math.Max(hi0, val); }
                return new SceneProp { Name = name, Type = type, Label = label, Order = order, Condition = cond, Editable = true,
                    Default = JsonValue.Create(val), Min = min, Max = max, Step = step is > 0 ? step : null, Fraction = fraction, Precision = precision };
            }
            case "color":
                return new SceneProp { Name = name, Type = type, Label = label, Order = order, Condition = cond, Editable = true,
                    Default = JsonValue.Create(FormatColor(ParseColor(v) ?? [1, 1, 1])) };
            case "combo":
            {
                var opts = new List<SceneComboOption>();
                if (o["options"] is JsonArray arr)
                    foreach (var on in arr)
                        if (on is JsonObject oo && ComboKey(oo["value"]) is string key && !opts.Any(x => x.Value == key))
                            opts.Add(new SceneComboOption(CleanLabel(Str(oo["label"]), key), key));
                if (opts.Count == 0) return null; // LWE requires options; nothing to pick
                string def = ComboKey(v) is string k && opts.Any(x => x.Value == k) ? k : opts[0].Value;
                return new SceneProp { Name = name, Type = type, Label = label, Order = order, Condition = cond, Editable = true,
                    Default = JsonValue.Create(def), Options = opts };
            }
            case "textinput":
                return new SceneProp { Name = name, Type = type, Label = label, Order = order, Condition = cond, Editable = true,
                    Default = JsonValue.Create(v is JsonValue jv && jv.TryGetValue<string>(out var s) ? s : v?.ToJsonString() ?? "") };
            case "text":
            case "group":
                if (label.Length == 0) return null; // an image-only / empty label: nothing to show (no remote images)
                return new SceneProp { Name = name, Type = type, Label = label, Order = order, Condition = cond };
            case "scenetexture":
                // "" = the slot's own texture (what every scene of the corpus has); a name = a texture of the scene's own
                return new SceneProp { Name = name, Type = type, Label = label, Order = order, Condition = cond, Editable = true,
                    Default = JsonValue.Create(Str(v) ?? ""), TakesVideo = video };
            case "file":
            case "directory":
                // a web wallpaper's file or folder (its page reads it); the core hands a scene's script only the string
                return new SceneProp { Name = name, Type = type, Label = label, Order = order, Condition = cond,
                    Unsupported = type == "file" ? "a web wallpaper's file — a scene can't read it" : "a web wallpaper's folder — a scene can't read it" };
            case "usershortcut":
                return new SceneProp { Name = name, Type = type, Label = label, Order = order, Condition = cond,
                    Unsupported = "a Windows app shortcut — no meaning on Linux" };
            default:
                return new SceneProp { Name = name, Type = type, Label = label, Order = order, Condition = cond,
                    Unsupported = $"unknown property type \"{rawType}\"" };
        }
    }

    // ---- values ------------------------------------------------------------------------------------

    // A value from the UI → WE's encoding for `p`, or an error. Equal to the default → the caller drops the
    // override ("use the scene's own").
    public static (JsonNode? Value, string? Error) Coerce(SceneProp p, JsonElement v)
    {
        if (!p.Editable) return (null, $"{p.Name}: {p.Type} properties can't be set here ({p.Unsupported ?? "a label"})");
        switch (p.Type)
        {
            case "bool":
                return v.ValueKind switch
                {
                    JsonValueKind.True => (JsonValue.Create(true), null),
                    JsonValueKind.False => (JsonValue.Create(false), null),
                    JsonValueKind.String when v.GetString() is "true" or "1" => (JsonValue.Create(true), null),
                    JsonValueKind.String when v.GetString() is "false" or "0" => (JsonValue.Create(false), null),
                    JsonValueKind.Number => (JsonValue.Create(v.GetDouble() != 0), null),
                    _ => (null, $"{p.Name}: expected true or false"),
                };
            case "slider":
            {
                double? d = v.ValueKind == JsonValueKind.Number ? v.GetDouble()
                    : v.ValueKind == JsonValueKind.String && double.TryParse(v.GetString(), NumberStyles.Float, CultureInfo.InvariantCulture, out var ds) ? ds : null;
                if (d is not double x || double.IsNaN(x) || double.IsInfinity(x)) return (null, $"{p.Name}: expected a number");
                if (p.Min is double lo && p.Max is double hi && hi > lo) x = Math.Clamp(x, lo, hi);
                if (!p.Fraction) x = Math.Round(x);
                return (JsonValue.Create(x), null);
            }
            case "color":
                return ParseColor(v) is { } c ? (JsonValue.Create(FormatColor(c)), null) : (null, $"{p.Name}: expected a colour (\"r g b\" 0–1, [r, g, b] or #rrggbb)");
            case "combo":
            {
                string? key = v.ValueKind switch
                {
                    JsonValueKind.String => v.GetString(),
                    JsonValueKind.Number => ComboKey(JsonNode.Parse(v.GetRawText())),
                    _ => null,
                };
                return key != null && p.Options!.Any(o => o.Value == key) ? (JsonValue.Create(key), null)
                    : (null, $"{p.Name}: not one of its options ({string.Join(", ", p.Options!.Select(o => o.Value))})");
            }
            case "textinput":
                if (v.ValueKind != JsonValueKind.String) return (null, $"{p.Name}: expected text");
                var t = v.GetString()!;
                return t.Length > MaxText ? (null, $"{p.Name}: longer than {MaxText} characters") : (JsonValue.Create(t), null);
            case "scenetexture":
            {
                // "" (none: the slot's own texture), its own default (a reset; a preset's image), or a file the user picked:
                // only ever Liascape's own copy (`SceneFiles.IsStored`) — a path the user names goes through
                // `SceneFiles.Take` first (AppOps.SetSceneProp), so no override names a file Liascape didn't check.
                // Guard: player-selftest SceneFileAssertions
                if (v.ValueKind != JsonValueKind.String) return (null, $"{p.Name}: expected a picked file");
                var f = v.GetString()!;
                if (f.Length == 0 || f == Str(p.Default) || f == Str(p.SceneDefault)) return (JsonValue.Create(f), null);
                if (!SceneFiles.IsStored(f)) return (null, $"{p.Name}: not a file picked for a scene");
                if (SceneFiles.IsVideo(f) && !p.TakesVideo) return (null, $"{p.Name}: this scene takes a picture here, not a video");
                return (JsonValue.Create(f), null);
            }
        }
        return (null, $"{p.Name}: can't be set");
    }

    // Two WE values of `p` mean the same (a colour by its components, a slider within 1e-9).
    public static bool SameValue(SceneProp p, JsonNode? a, JsonNode? b) => (ToPlayer(p, a), ToPlayer(p, b)) switch
    {
        (double x, double y) => Math.Abs(x - y) < 1e-9,
        (double[] x, double[] y) => x.Zip(y).All(z => Math.Abs(z.First - z.Second) < 1e-6),
        var (x, y) => Equals(x, y),
    };

    // WE encoding → what the player's `scene_props` carries (docs/player/modules/scene-source.md).
    public static object? ToPlayer(SceneProp p, JsonNode? v) => p.Type switch
    {
        "bool" => Truthy(v),
        "slider" => Num(v) ?? 0.0,
        "color" => ParseColor(v) is { } c ? c : new double[] { 1, 1, 1 },
        "combo" or "textinput" => Str(v) ?? v?.ToJsonString() ?? "",
        "scenetexture" => Str(v) ?? "",
        _ => null,
    };

    // The item's saved overrides (index), the parsed properties, merged: name → effective WE value.
    public static Dictionary<string, JsonNode?> Effective(IReadOnlyList<SceneProp> props, IReadOnlyDictionary<string, JsonElement>? overrides,
        IReadOnlyDictionary<string, JsonElement>? transient = null)
    {
        var d = new Dictionary<string, JsonNode?>();
        foreach (var p in props)
        {
            if (!p.Editable) continue;
            JsonNode? v = p.Default;
            if (overrides != null && overrides.TryGetValue(p.Name, out var ov) && Coerce(p, ov) is ({ } c, null)) v = c;
            if (transient != null && transient.TryGetValue(p.Name, out var tv) && Coerce(p, tv) is ({ } t, null)) v = t;
            d[p.Name] = v;
        }
        return d;
    }

    // The player's `scene_props` map for an item (`ForItem`: a preset's properties carry its values as their defaults).
    public static SortedDictionary<string, object?> PlayerMap(string sceneDir, IReadOnlyDictionary<string, JsonElement>? overrides,
        IReadOnlyDictionary<string, JsonElement>? transient = null)
    {
        // a plain scene with nothing set sends nothing: its project.json isn't even read
        if ((overrides == null || overrides.Count == 0) && (transient == null || transient.Count == 0) && Presets.Read(sceneDir) == null)
            return new SortedDictionary<string, object?>(StringComparer.Ordinal);
        return PlayerMap(ForItem(sceneDir), overrides, transient);
    }

    // Per editable property: a drag's transient value, else the card's override, else a preset's value — each layer only
    // where `Coerce` accepts it — encoded for the player. The scene's own default is never sent (LWE loads it itself), so
    // a plain scene sends only its overrides; `WithResets` sends `PlayerDefault` (on a preset, the preset's value) for a
    // name the source still runs and the map lacks. Guard: player-selftest PresetLayerAssertions
    public static SortedDictionary<string, object?> PlayerMap(IReadOnlyList<SceneProp> props, IReadOnlyDictionary<string, JsonElement>? overrides,
        IReadOnlyDictionary<string, JsonElement>? transient = null)
    {
        var m = new SortedDictionary<string, object?>(StringComparer.Ordinal);
        foreach (var p in props)
        {
            // a scenetexture: the card's picked file (`Coerce`: only a copy Liascape made), else a preset's own image or video
            // (its absolute path, `WithPreset`); the scene's own default is never sent, even one naming a file that exists.
            // The preset's file is checked again here: the cached merge doesn't see it go
            if (p.Type == "scenetexture")
            {
                string? tex = p.PresetImage && Str(p.Default) is { } image && File.Exists(image) ? image : null;
                if (overrides != null && overrides.TryGetValue(p.Name, out var tov) && Coerce(p, tov) is ({ } tc, null)) tex = Str(tc);
                // a preset's slot set back to the scene's own (the scene's word, never checked): a name in the scene, never a path
                if (tex != null && tex.StartsWith('/') && tex == Str(p.SceneDefault)) tex = "";
                if (tex != null) m[p.Name] = tex;
                continue;
            }
            if (!p.Editable) continue;
            JsonNode? v = SameValue(p, p.Default, p.SceneDefault) ? null : p.Default;
            if (overrides != null && overrides.TryGetValue(p.Name, out var ov) && Coerce(p, ov) is ({ } c, null)) v = c;
            if (transient != null && transient.TryGetValue(p.Name, out var tv) && Coerce(p, tv) is ({ } t, null)) v = t;
            if (v != null) m[p.Name] = ToPlayer(p, v);
        }
        return m;
    }

    // The player-encoded default of `name` (a reset: LWE has no "reset to default", so the default is sent). A
    // scenetexture's: a preset's own image, else the scene's own texture name, or "" (the slot's own texture) where the
    // scene's own default is an absolute path: the core is told only of files Liascape checked.
    // Guard: player-selftest SceneFileAssertions
    public static object? PlayerDefault(string sceneDir, string name) => Find(sceneDir, name) switch
    {
        { Type: "scenetexture" } p => p.PresetImage && Str(p.Default) is { } image && File.Exists(image) ? image
            : Str(p.Default) is { } d && !d.StartsWith('/') ? d : "",
        { Editable: true } p => ToPlayer(p, p.Default),
        _ => null,
    };

    // ---- the payload of GET /library/scene-props ----------------------------------------------------

    // a property's row; the camelCase names are the wire's (the self-test serializes it with the default options too)
    public sealed record PropRow(string name, string type, string label, double order, string? condition, bool visible, bool editable,
        string? unsupported, JsonNode? @default, JsonNode? value, bool overridden, double? min, double? max, double? step, bool fraction,
        int? precision, List<SceneComboOption>? options, FileRow? file, string[]? accepts);
    public sealed record FileRow(string? path, string name, string kind, bool missing, string? version);

    public static List<PropRow> Describe(string sceneDir, IReadOnlyDictionary<string, JsonElement>? overrides)
    {
        var props = ForItem(sceneDir);
        var eff = Effective(props, overrides);
        return props.Select(p =>
        {
            bool overridden = p.Editable && overrides != null && overrides.ContainsKey(p.Name);
            return new PropRow(p.Name, p.Type, p.Label, p.Order, p.Condition, Visible(p.Condition, eff), p.Editable, p.Unsupported,
                p.Default, p.Editable ? eff[p.Name] : null, overridden, p.Min, p.Max, p.Step, p.Fraction, p.Precision, p.Options,
                p.Type == "scenetexture" ? TextureFile(Str(eff[p.Name])) : null,
                p.Type == "scenetexture"
                    ? (p.TakesVideo ? SceneFiles.PictureExtensions.Concat(SceneFiles.VideoExtensions) : SceneFiles.PictureExtensions).ToArray()
                    : null);
        }).ToList();
    }

    // What a scenetexture's row shows for its value: a file (a pick, a preset's own: its name, picture or video, whether
    // it's there, and its `version` stamp, LibraryService.FilesVersionOf, which the preview's URL carries so a file replaced at
    // the same path, as a Workshop update does, shows its new picture) for the preview, a texture of the scene's own (no file
    // to show), or nothing ("": the slot's own texture). Guard: --probe probe-sidebar.js lib:sceneFile:replaced
    private static FileRow? TextureFile(string? v) => v switch
    {
        null or "" => null,
        ['/', ..] => new FileRow(v, Path.GetFileName(v), SceneFiles.IsVideo(v) ? "video" : "picture", !File.Exists(v), LibraryService.FilesVersionOf(v)),
        _ => new FileRow(null, v, "scene", false, null),
    };

    // ---- conditions ---------------------------------------------------------------------------------

    // WE shows a property when its `condition` (JS, e.g. `a.value && (b.value || c.value == "3")`) is truthy.
    // A subset of JS evaluated here: `name.value` (the effective value: bool / number / combo key or text as a
    // string), literals (true, false, numbers, '…'/"…"), ! && || == != === !== < <= > >=, parentheses, and
    // `x.value = v` (an assignment in WE's JS — evaluates to v). Loose equality like JS (a bool or a numeric
    // string compares as a number). Anything it can't parse → visible (never hide a control by mistake).
    public static bool Visible(string? condition, IReadOnlyDictionary<string, JsonNode?> values)
    {
        if (string.IsNullOrWhiteSpace(condition)) return true;
        try
        {
            var e = new Cond(condition, values);
            var r = e.Or();
            e.Skip();
            return e.AtEnd ? Truth(r) : true;
        }
        catch { return true; }
    }

    // Does the evaluator understand `condition` (self-test: every condition of the real corpus must)?
    public static bool ConditionParses(string condition)
    {
        try { var e = new Cond(condition, new Dictionary<string, JsonNode?>()) { LenientIds = true }; e.Or(); e.Skip(); return e.AtEnd; }
        catch { return false; }
    }

    private sealed class Cond(string s, IReadOnlyDictionary<string, JsonNode?> values)
    {
        // a bare identifier (not `<name>.value`, not a literal) is a ReferenceError in WE's JS: evaluation gives up
        // (→ visible); `ConditionParses` only checks the syntax
        public bool LenientIds { get; init; }
        private int _i;
        public bool AtEnd => _i >= s.Length;
        public void Skip() { while (_i < s.Length && char.IsWhiteSpace(s[_i])) _i++; }
        private bool Eat(string tok)
        {
            Skip();
            if (string.CompareOrdinal(s, _i, tok, 0, tok.Length) != 0) return false;
            _i += tok.Length; return true;
        }
        public object? Or() { var l = And(); while (Eat("||")) { var r = And(); l = Truth(l) ? l : r; } return l; }
        private object? And() { var l = Eq(); while (Eat("&&")) { var r = Eq(); l = !Truth(l) ? l : r; } return l; }
        private object? Eq()
        {
            var l = Rel();
            while (true)
            {
                if (Eat("===")) { l = StrictEq(l, Rel()); continue; }
                if (Eat("!==")) { l = !StrictEq(l, Rel()); continue; }
                if (Eat("==")) { l = LooseEq(l, Rel()); continue; }
                if (Eat("!=")) { l = !LooseEq(l, Rel()); continue; }
                Skip();
                if (_i < s.Length && s[_i] == '=' ) { _i++; l = Rel(); continue; } // `x.value=true`: JS assignment → its value
                return l;
            }
        }
        private object? Rel()
        {
            var l = Add();
            while (true)
            {
                if (Eat("<=")) { l = ToNum(l) <= ToNum(Add()); continue; }
                if (Eat(">=")) { l = ToNum(l) >= ToNum(Add()); continue; }
                Skip();
                if (_i < s.Length && s[_i] == '<') { _i++; l = ToNum(l) < ToNum(Add()); continue; }
                if (_i < s.Length && s[_i] == '>') { _i++; l = ToNum(l) > ToNum(Add()); continue; }
                return l;
            }
        }
        // `+` / `-` (JS: a string on either side of + concatenates, else numbers)
        private object? Add()
        {
            var l = Unary();
            while (true)
            {
                Skip();
                if (_i < s.Length && s[_i] == '+') { _i++; var r = Unary(); l = l is string || r is string ? $"{JsStr(l)}{JsStr(r)}" : ToNum(l) + ToNum(r); continue; }
                if (_i < s.Length && s[_i] == '-') { _i++; l = ToNum(l) - ToNum(Unary()); continue; }
                return l;
            }
        }
        private static string JsStr(object? v) => v switch
        {
            null => "undefined",
            bool b => b ? "true" : "false",
            double d => d.ToString(CultureInfo.InvariantCulture),
            _ => v.ToString() ?? "",
        };
        private object? Unary()
        {
            Skip();
            if (_i < s.Length && s[_i] == '!' && !(_i + 1 < s.Length && s[_i + 1] == '=')) { _i++; return !Truth(Unary()); }
            if (_i < s.Length && s[_i] == '-') { _i++; return -ToNum(Unary()); }
            return Primary();
        }
        private object? Primary()
        {
            Skip();
            if (_i >= s.Length) throw new FormatException("end");
            char c = s[_i];
            if (c == '(') { _i++; var v = Or(); if (!Eat(")")) throw new FormatException(")"); return v; }
            if (c is '"' or '\'')
            {
                int end = s.IndexOf(c, _i + 1);
                if (end < 0) throw new FormatException("string");
                var str = s.Substring(_i + 1, end - _i - 1); _i = end + 1; return str;
            }
            if (char.IsDigit(c) || c == '.')
            {
                int st = _i; while (_i < s.Length && (char.IsDigit(s[_i]) || s[_i] == '.')) _i++;
                return double.Parse(s.AsSpan(st, _i - st), NumberStyles.Float, CultureInfo.InvariantCulture);
            }
            if (char.IsLetter(c) || c is '_' or '$')
            {
                // `a.value`, and JS's `a. value` / `a .value` (whitespace around a member access is legal; corpus)
                var parts = new List<string> { Ident() };
                while (true)
                {
                    int save = _i; Skip();
                    if (_i < s.Length && s[_i] == '.') { _i++; Skip(); if (_i < s.Length && (char.IsLetter(s[_i]) || s[_i] is '_' or '$')) { parts.Add(Ident()); continue; } throw new FormatException("member"); }
                    _i = save; break;
                }
                if (parts.Count == 1)
                {
                    switch (parts[0])
                    {
                        case "true": return true;
                        case "false": return false;
                        case "null" or "undefined": return null;
                    }
                    if (!LenientIds) throw new FormatException($"bare identifier {parts[0]}");
                    return null;
                }
                if (parts.Count != 2 || parts[1] != "value") { if (!LenientIds) throw new FormatException("member"); return null; }
                var name = parts[0];
                if (!values.TryGetValue(name, out var n) || n == null) return null;
                return n.GetValueKind() switch
                {
                    JsonValueKind.True => true,
                    JsonValueKind.False => false,
                    JsonValueKind.Number => n.GetValue<double>(),
                    JsonValueKind.String => n.GetValue<string>(),
                    _ => null,
                };
            }
            throw new FormatException($"unexpected '{c}'");
        }
        private string Ident()
        {
            int st = _i; while (_i < s.Length && (char.IsLetterOrDigit(s[_i]) || s[_i] is '_' or '$')) _i++;
            return s[st.._i];
        }
    }

    private static bool Truth(object? v) => v switch
    {
        null => false,
        bool b => b,
        double d => d != 0 && !double.IsNaN(d),
        string s => s.Length > 0,
        _ => true,
    };

    private static double ToNum(object? v) => v switch
    {
        null => double.NaN,
        bool b => b ? 1 : 0,
        double d => d,
        string s => s.Trim().Length == 0 ? 0 : double.TryParse(s, NumberStyles.Float, CultureInfo.InvariantCulture, out var d) ? d : double.NaN,
        _ => double.NaN,
    };

    private static bool StrictEq(object? a, object? b) => (a, b) switch
    {
        (null, null) => true,
        (double x, double y) => x == y,
        (string x, string y) => x == y,
        (bool x, bool y) => x == y,
        _ => false,
    };

    // JS `==`: null only equals null; same type → strict; otherwise both to numbers (bool → 0/1, string → Number()).
    private static bool LooseEq(object? a, object? b)
    {
        if (a == null || b == null) return a == null && b == null;
        if (a.GetType() == b.GetType()) return StrictEq(a, b);
        return ToNum(a) == ToNum(b);
    }

    // ---- helpers --------------------------------------------------------------------------------------

    private static string? Str(JsonNode? n) => n is JsonValue v && v.TryGetValue<string>(out var s) ? s : null;

    private static double? Num(JsonNode? n)
    {
        if (n is not JsonValue v) return null;
        if (v.TryGetValue<double>(out var d)) return d;
        if (v.TryGetValue<long>(out var l)) return l;
        if (v.TryGetValue<int>(out var i)) return i;
        if (v.TryGetValue<JsonElement>(out var e) && e.ValueKind == JsonValueKind.Number) return e.GetDouble();
        if (v.TryGetValue<string>(out var s) && double.TryParse(s, NumberStyles.Float, CultureInfo.InvariantCulture, out var ds)) return ds;
        return null;
    }

    private static bool Truthy(JsonNode? n) => n?.GetValueKind() switch
    {
        JsonValueKind.True => true,
        JsonValueKind.Number => Num(n) is double d && d != 0,
        JsonValueKind.String => Str(n) is "true" or "1",
        _ => false,
    };

    // LWE's combo key: a numeric value → std::to_string(value.get<int>()) (truncated), a string as is.
    private static string? ComboKey(JsonNode? n) => n?.GetValueKind() switch
    {
        JsonValueKind.String => Str(n),
        JsonValueKind.Number => ((long)Math.Truncate(Num(n) ?? 0)).ToString(CultureInfo.InvariantCulture),
        JsonValueKind.True => "1",
        JsonValueKind.False => "0",
        _ => null,
    };

    // "r g b" (0–1 floats; any component > 1 → the whole colour is 0–255, as WE accepts both), [r, g, b], or
    // #rrggbb → [r, g, b] in 0–1.
    public static double[]? ParseColor(JsonNode? n) => n switch
    {
        JsonArray a => ColorFrom(a.Select(x => Num(x)).ToList()),
        JsonValue v when Str(v) is string s => ParseColorText(s),
        _ => null,
    };

    private static double[]? ParseColor(JsonElement e) => e.ValueKind switch
    {
        JsonValueKind.Array => ColorFrom(e.EnumerateArray().Select(x => x.ValueKind == JsonValueKind.Number ? x.GetDouble() : (double?)null).ToList()),
        JsonValueKind.String => ParseColorText(e.GetString()!),
        _ => null,
    };

    private static double[]? ParseColorText(string s)
    {
        s = s.Trim();
        if (s.StartsWith('#') && s.Length == 7 && int.TryParse(s.AsSpan(1), NumberStyles.HexNumber, CultureInfo.InvariantCulture, out var hex))
            return [((hex >> 16) & 255) / 255.0, ((hex >> 8) & 255) / 255.0, (hex & 255) / 255.0];
        var parts = s.Split([' ', ',', '\t'], StringSplitOptions.RemoveEmptyEntries);
        return ColorFrom(parts.Select(p => double.TryParse(p, NumberStyles.Float, CultureInfo.InvariantCulture, out var d) ? d : (double?)null).ToList());
    }

    private static double[]? ColorFrom(List<double?> c)
    {
        if (c.Count is < 3 or > 4 || c.Take(3).Any(x => x is null || double.IsNaN(x.Value))) return null;
        var rgb = c.Take(3).Select(x => x!.Value).ToArray();
        if (rgb.Any(x => x > 1)) rgb = rgb.Select(x => x / 255.0).ToArray();
        return rgb.Select(x => Math.Round(Math.Clamp(x, 0, 1), 6)).ToArray();
    }

    public static string FormatColor(double[] c) => string.Join(' ', c.Take(3).Select(x => x.ToString("0.######", CultureInfo.InvariantCulture)));

    private static readonly Dictionary<string, string> UiKeys = new()
    {
        ["ui_browse_properties_scheme_color"] = "Scheme color",
        ["ui_browse_properties_brightness"] = "Brightness",
        ["ui_browse_properties_alignment"] = "Alignment",
        ["ui_editor_effect_local_contrast_title"] = "Local contrast",
    };

    // A property's `text` → plain text: HTML tags dropped (labels carry <hr>, <h4>, <a>, <img> — never rendered:
    // no remote images, no links), entities decoded, whitespace collapsed; a `ui_*` localisation key →
    // its English text (or humanised); empty → `fallback`.
    public static string CleanLabel(string? text, string fallback)
    {
        if (string.IsNullOrWhiteSpace(text)) return fallback;
        var t = text.Trim();
        if (t.StartsWith("ui_", StringComparison.Ordinal) && !t.Contains(' '))
        {
            if (UiKeys.TryGetValue(t, out var known)) return known;
            var words = t.Split('_', StringSplitOptions.RemoveEmptyEntries).Skip(1)
                .Where(w => w is not ("browse" or "properties" or "editor" or "title")).ToList();
            if (words.Count == 0) return fallback;
            var h = string.Join(' ', words);
            return char.ToUpperInvariant(h[0]) + h[1..];
        }
        t = Regex.Replace(t, @"<\s*(br|hr|/p|/h\d|/div|/li)\b[^>]*>", " ", RegexOptions.IgnoreCase);
        t = Regex.Replace(t, "<[^>]*>", "");
        t = WebUtility.HtmlDecode(t);
        var sb = new StringBuilder(t.Length);
        foreach (var ch in t)
            if (ch is '‎' or '‏' or '​') continue; // invisible marks (padding in some labels)
            else sb.Append(char.IsWhiteSpace(ch) ? ' ' : ch);
        var r = Regex.Replace(sb.ToString(), " {2,}", " ").Trim();
        return r.Length == 0 ? fallback : r;
    }
}
