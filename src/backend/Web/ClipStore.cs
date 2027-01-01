using System;
using System.Collections.Concurrent;
using System.Collections.Generic;
using System.Diagnostics;
using System.Globalization;
using System.IO;
using System.Linq;
using System.Security.Cryptography;
using System.Text;
using System.Text.Json;
using System.Text.RegularExpressions;
using System.Threading;
using System.Threading.Tasks;
using Liascape.Helpers;
using Microsoft.AspNetCore.Http;

namespace Liascape.Web;

// The video preview clips (`GET /clip`): what every card on screen plays unhovered when "Not hovered" reaches its video
// (app/ui/src/components/clipSource.ts). A full-size <video> per card can't: it keeps one of Chromium's 6 connections to
// the media origin while it plays and decodes 1080p-4K frames for a box a few hundred pixels wide
// (docs/decisions.md § "Play every on-screen video preview, each as a small clip").
//
// One clip per item, sized to the box it plays in and kept as long as the item is in the library:
//   - the width: the box's device pixels × the quality's factor (the UI sends them), as wide as an object-fit: cover of the
//     source's own shape needs (a 16:9 video in a square box needs 16/9 of the box's width), snapped up to WIDTHS so cards
//     share clips, never wider than the source. The clip keeps the source's shape: the card crops it, so a shape change
//     never re-encodes.
//   - full length up to CAP_SECONDS, made in the background one at a time (`nice -n 19 ionice -c3`), behind every short
//     clip. Until it exists, a SHORT_SECONDS stand-in plays (made at once on the request); the full clip replaces it.
//   - re-made for a box wider than the stored clip; a smaller box keeps the bigger clip (the browser downscales it). Shrunk
//     only when the stored one is 2x wider than needed (3-4x the bytes), only while the app is inactive (`POST
//     /clip/shrink`), never for a card on screen, and a library item's never below its Library card's width (the card
//     box the page reports: PreviewBackfill.Box). A bigger card box re-makes the narrower library clips up front, the
//     preview backfill's way (PreviewBackfill.Missing), never card by card as the grid scrolls.
//   - always at exactly the quality Settings names, up AND down (a lower one frees its space): a change settles first, then
//     the sweep re-makes the whole library (§ the library follows "Video preview quality").
//   - a card's local .gif preview, under "Play GIF previews as videos", is a source like a video: its clips are made, sized,
//     kept and removed the same way (Lead cuts its fade-from-black).
//   - a replaced file goes after GRACE, so a card still playing it can hand over to the new one first; a name that is the
//     item's clip again before then (re-made under it, or kept) stays (Superseded).
//   - deleted with its library item (trash, delete, clear) and at start-up when its source is gone, not when it is only on a
//     drive that is away; clips of items outside the library (Browse's Wallpaper Engine folder) share a size-capped LRU
//     (OUTSIDE_CAP).
// Every clip file is immutable under its name (`v`), which the UI puts in the <video> URL: a URL never changes content
// under Chromium's media cache. Guard: matrix clip:params, clip:size, clip:shortToFull, clip:hoverHandoff.
public static class ClipStore
{
    public const int SHORT_SECONDS = 10;
    // A cap, because a preview loops on screen the whole time: 5 min holds nearly every wallpaper whole (they loop in
    // 10 s - 3 min) at a bounded size; a longer video's clip is its first 5 min, a cut where the loop jumps back.
    public const int CAP_SECONDS = 300;
    private static readonly int[] WIDTHS = [240, 320, 480, 640, 960, 1280, 1920];
    // name, fps cap, x264 CRF: a higher one never looks worse than a lower one (an upgrade only goes up). TypicalMb: a full
    // clip's size on medium cards, measured over real wallpapers; Settings' card preview shows it until this store holds
    // clips of that quality to take the median of (`GET /clip/qualities`)
    private static readonly (string Name, int Fps, int Crf, double TypicalMb)[] QUALITY =
        [("low", 24, 31, 0.8), ("mid", 30, 27, 1.8), ("high", 60, 23, 4.5)];
    private static readonly long OUTSIDE_CAP = 1024L * 1024 * 1024;
    private static readonly TimeSpan GRACE = EnvMs("LIASCAPE_CLIP_GRACE_MS", 90_000);
    // the hermetic sweep test shortens the waits (scripts/test-clip-sweep.sh)
    private static TimeSpan EnvMs(string name, int ms) =>
        TimeSpan.FromMilliseconds(int.TryParse(Environment.GetEnvironmentVariable(name), NumberStyles.None, CultureInfo.InvariantCulture, out var v) && v > 0 ? v : ms);
    // a card asks again every few seconds while it waits for a better clip (clipSource.ts POLL_MS); a job nobody asked for
    // within this window belongs to cards that left the screen and is dropped
    private static readonly TimeSpan ASK_WINDOW = TimeSpan.FromSeconds(15);
    // Chromium's media loader reads ahead a few MB and then stops reading a response, keeping its connection; one capped
    // range per request lets that connection go back to the pool between reads (the media origin has 6)
    private const long CHUNK = 1L << 20;

    private static readonly Regex NameRe = new(@"^([0-9a-f]{24})_([0-9a-f]{8})_(\d{2,4})_([0-2])_(full|short)\.mp4$", RegexOptions.Compiled);
    private static readonly Regex RangeRe = new(@"^bytes=(\d{0,18})-(\d{0,18})$", RegexOptions.Compiled);

    public static string Dir => Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.UserProfile), ".cache", "liascape", "video_clips");

    private sealed record Clip(string Name, string Item, string Stamp, int W, int Q, bool Full, DateTime Mtime);
    private sealed record Src(int W, int H, double Dur);

    public static int ParseQuality(string? q) => q switch { "low" => 0, "mid" => 1, "high" => 2, _ => -1 };

    private static string Hex(string s, int n) => Convert.ToHexString(SHA256.HashData(Encoding.UTF8.GetBytes(s)))[..n].ToLowerInvariant();
    private static string ItemId(string path) => Hex(path, 24);
    private static string StampOf(FileInfo fi) => Hex($"{FileStamp.WriteTime(fi).Ticks}|{fi.Length}", 8);

    private static Clip? Parse(string file)
    {
        if (NameOnly(file) is not Clip c) return null;
        DateTime mt; try { mt = File.GetLastWriteTimeUtc(file); } catch { mt = default; }
        return c with { Mtime = mt };
    }
    // what a clip's name says (no stat: its age unknown)
    private static Clip? NameOnly(string file)
    {
        var name = Path.GetFileName(file);
        var m = NameRe.Match(name);
        if (!m.Success) return null;
        return new(name, m.Groups[1].Value, m.Groups[2].Value, int.Parse(m.Groups[3].Value, CultureInfo.InvariantCulture),
            int.Parse(m.Groups[4].Value, CultureInfo.InvariantCulture), m.Groups[5].Value == "full", default);
    }
    private static List<Clip> ClipsOf(string item)
    {
        try { return Directory.GetFiles(Dir, item + "_*.mp4").Select(Parse).OfType<Clip>().ToList(); } catch { return []; }
    }
    private static string SrcFile(string item) => Path.Combine(Dir, item + ".src");
    private static void WriteSrc(string item, string path)
    {
        var f = SrcFile(item);
        try { if (!File.Exists(f) || File.ReadAllText(f) != path) AtomicFile.WriteAllText(f, path); } catch { }
    }
    private static string? ReadSrc(string item) { try { return File.ReadAllText(SrcFile(item)); } catch { return null; } }
    private static void Delete(string name) { try { File.Delete(Path.Combine(Dir, name)); } catch { } }

    // ---- the source: its size and length, probed once per version of the file -----------------------------------------
    // A size that couldn't be read just now (ffprobe out of its time on a busy or sleeping disk, a read error, a file that isn't
    // there this moment) is no verdict on the file: it is asked again, after PROBE_RETRY, then twice as long each time (an hour
    // at most), so a file that hangs every read costs one probe an hour. What ffprobe itself can't make sense of stays so until
    // the file changes (the key holds its stamp). Guard: scripts/test-clip-sweep.sh case 15
    private static readonly TimeSpan PROBE_RETRY = EnvMs("LIASCAPE_CLIP_PROBE_RETRY_MS", 60_000);
    private sealed record Probed(Src? Src, int Tries = 0, DateTime? Again = null);
    private static readonly ConcurrentDictionary<string, Lazy<Probed>> _probed = new();
    private static Src? Probe(string path, string stamp) => ProbeOf(path, stamp).Src;
    private static Probed ProbeOf(string path, string stamp)
    {
        var key = path + "|" + stamp;
        var known = _probed.GetOrAdd(key, _ => new(() => ReadSize(path, 1)));
        if (known.Value.Again is not { } at || DateTime.UtcNow < at) return known.Value;
        int tries = known.Value.Tries + 1;
        _probed.TryUpdate(key, new(() => ReadSize(path, tries)), known);
        return _probed[key].Value;
    }
    private static readonly string[] UNREAD = ["Input/output error", "No such file or directory", "Stale file handle", "No such device", "Transport endpoint is not connected"];
    private static Probed ReadSize(string path, int tries)
    {
        Probed Later() => new(null, tries, DateTime.UtcNow + TimeSpan.FromMilliseconds(Math.Min(PROBE_RETRY.TotalMilliseconds * Math.Pow(2, Math.Min(tries, 20) - 1), 3_600_000)));
        try
        {
            var probe = ChildProcess.RunAsync("ffprobe",
                ["-v", "error", "-select_streams", "v:0", "-show_entries", "stream=width,height:format=duration", "-of", "json", path],
                TimeSpan.FromSeconds(20)).GetAwaiter().GetResult();
            if (probe.Exit == null || (!probe.Ok && UNREAD.Any(e => probe.Err.Contains(e, StringComparison.Ordinal)))) return Later();
            using var j = JsonDocument.Parse(probe.Out);
            var s = j.RootElement.GetProperty("streams")[0];
            double dur = 0;
            if (j.RootElement.TryGetProperty("format", out var f) && f.TryGetProperty("duration", out var d))
                double.TryParse(d.GetString(), NumberStyles.Float, CultureInfo.InvariantCulture, out dur);
            int w = s.GetProperty("width").GetInt32(), h = s.GetProperty("height").GetInt32();
            return new(w > 0 && h > 0 ? new Src(w, h, dur) : null);
        }
        catch (OperationCanceledException) { return Later(); } // the stop ended it
        catch { return new(null); }
    }

    // A gif preview played as a video ("Play GIF previews as videos", AppSettings.GifPreviewsAsVideo) is a clip like any other,
    // made from the .gif: it starts where the gif's leading fade-from-black ends, as /anim's trimmed gif does
    // (ServerHost.LeadingBlack), or its loop flashes black. Looked for once per version of the file; a video has none.
    private static readonly ConcurrentDictionary<string, double> _lead = new();
    private static double Lead(string path, string stamp, bool background) =>
        !path.EndsWith(".gif", StringComparison.OrdinalIgnoreCase) ? 0
            : _lead.GetOrAdd(path + "|" + stamp, _ => ServerHost.LeadingBlack(path, background));

    // the clip width a box of boxW × boxH device pixels needs (object-fit: cover of the source's shape), snapped up to WIDTHS,
    // never wider than the source
    private static int TargetWidth(Src s, int boxW, int boxH)
        => SnapUp(s, Math.Max(boxW, boxH * (double)s.W / s.H));
    // the clip width a card box of boxW × boxH device px needs at quality q (the box × q's factor, as a card on screen asks:
    // clipSource.ts)
    private static int CardWidth(Src s, int boxW, int boxH, int q)
        => TargetWidth(s, (int)Math.Round(boxW * FACTOR[q]), (int)Math.Round(boxH * FACTOR[q]));
    // the width the Library's cards need for a library item's clip: the card box the page last reported (POST /previews/seen,
    // PreviewBackfill.Box) at quality q; 0 for a clip outside the library (Browse's cards: no box known) or no box yet
    private static int LibraryCardWidth(string path, Src s, int q)
        => path.StartsWith(LibraryStore.Root.TrimEnd('/') + "/", StringComparison.Ordinal) && PreviewBackfill.Box is { } b ? CardWidth(s, b.W, b.H, q) : 0;
    private static int SnapNear(Src s, double need)
    {
        int b = WIDTHS.OrderBy(x => Math.Abs(Math.Log(x / need))).First();
        return Math.Max(2, Math.Min(b, s.W & ~1));
    }
    private static int SnapUp(Src s, double need)
    {
        int b = WIDTHS.FirstOrDefault(x => x >= need);
        if (b == 0) b = WIDTHS[^1];
        return Math.Max(2, Math.Min(b, s.W & ~1));
    }

    // ---- GET /clip ------------------------------------------------------------------------------------------------------
    //   ?path=&w=&h=&q=&info=1  →  {v, full, pending, q}: the clip to play now for a box of w × h device pixels at quality q
    //                              (low|mid|high); queues a better one when needed (pending: a newer clip is coming, ask again)
    //        &exact=1           →  a clip of exactly quality q (Settings' card preview shows the chosen quality, not the
    //                              better clip the library keeps): the stored full one when it is that quality, else a
    //                              SHORT_SECONDS sample made on the request, in seconds; the full clip still queues as above
    //   ?path=&v=               →  that clip's bytes (one capped range per request)
    //   ?path=&w=&h=[&q=]       →  the bytes of the clip `info` would name
    // Every parameter is checked here; only numbers from these tables reach ffmpeg's arguments.
    public static async Task<IResult> Handle(HttpContext ctx, string? path)
    {
        if (!ApiSecurity.MediaAllowed(path)) return Results.Json(new { error = "not a library path" }, statusCode: 403);
        if (!File.Exists(path)) return Results.NotFound();
        var qs = ctx.Request.Query;
        string? v = qs["v"].FirstOrDefault();
        if (v != null)
        {
            var c = Parse(v + ".mp4");
            if (c == null || c.Item != ItemId(path!)) return Results.Json(new { error = "bad clip id" }, statusCode: 400);
            var file = Path.Combine(Dir, c.Name);
            if (!File.Exists(file)) return Results.NotFound();
            Touch(file);
            return Bytes(ctx.Request, file);
        }
        bool info = qs["info"].FirstOrDefault() == "1";
        if (!int.TryParse(qs["w"].FirstOrDefault(), NumberStyles.None, CultureInfo.InvariantCulture, out int w)
            || !int.TryParse(qs["h"].FirstOrDefault(), NumberStyles.None, CultureInfo.InvariantCulture, out int h))
            return Results.Json(new { error = "w and h: the box in device pixels" }, statusCode: 400);
        int q = qs["q"].FirstOrDefault() is string qn ? ParseQuality(qn) : 1; // no q: mid
        if (q < 0) return Results.Json(new { error = "q: low, mid or high" }, statusCode: 400);
        w = Math.Clamp(w, 16, 8192); h = Math.Clamp(h, 16, 8192);
        var r = await Info(path!, w, h, q, qs["exact"].FirstOrDefault() == "1");
        // q: the quality the named clip was made at (a higher one than asked can serve; a lower one while pending is being raised)
        if (info) return Results.Json(new InfoAnswer(r.V, r.Full, r.Pending, r.V == null ? null : QUALITY[r.Q].Name));
        if (r.V == null) return Results.StatusCode(502);
        var f2 = Path.Combine(Dir, r.V + ".mp4");
        return File.Exists(f2) ? Bytes(ctx.Request, f2) : Results.StatusCode(502);
    }

    private static void Touch(string file) { try { File.SetLastAccessTimeUtc(file, DateTime.UtcNow); } catch { } }

    [ApiShape] public sealed record InfoAnswer(string? V, bool Full, bool Pending, string? Q);
    private sealed record InfoResult(string? V, bool Full, bool Pending, int Q = 0);
    private static async Task<InfoResult> Info(string path, int boxW, int boxH, int q, bool exact)
    {
        Directory.CreateDirectory(Dir);
        var fi = new FileInfo(path);
        string item = ItemId(path), stamp = StampOf(fi);
        var probed = await Task.Run(() => ProbeOf(path, stamp));
        if (probed.Src is not { } src)
        {
            // what was made of it before plays on (`exact`: only one of that quality); a size not read yet is "ask again" (the
            // card asks only while `pending`) until there is a full clip
            var own = ClipsOf(item).Where(c => c.Stamp == stamp && (!exact || c.Q == q)).ToList();
            var had = Best(own.Where(c => c.Full)) ?? Best(own);
            return new(had == null ? null : Stem(had), had is { Full: true }, had is not { Full: true } && probed.Again != null, had?.Q ?? 0);
        }
        WriteSrc(item, path);
        int want = TargetWidth(src, boxW, boxH);
        var mine = ClipsOf(item).Where(c => c.Stamp == stamp).ToList();
        var full = Best(mine.Where(c => c.Full));
        if (exact)
        {
            // the library's own clip follows the setting through the sweep, never through this preview: until it is re-made
            // the preview plays a sample of exactly q. Its box (the preview's) never sizes the library's clip: want 0 =
            // carry the stored width over. A first full clip queues as for a card.
            if (full == null || (full.Q == q && full.W < want)) Enqueue(path, item, Math.Max(want, full?.W ?? 0), q);
            bool coming = full != null && full.Q != q && SweepAsk(path, item, 0, q);
            if (full != null && full.Q == q && full.W >= want) return new(Stem(full), true, Queued(item), q);
            var sample = Best(mine.Where(c => !c.Full && c.Q == q && c.W >= want)) ?? await MakeNow(path, item, stamp, want, q, full: false);
            // pending: a full clip of this quality is on its way (the queue or the sweep)
            return new(sample == null ? null : Stem(sample), false, Queued(item) || coming, sample?.Q ?? q);
        }
        if (full != null)
        {
            if (full.Q == q)
            {
                if (full.W < want) Enqueue(path, item, Math.Max(want, LibraryCardWidth(path, src, q)), q);
                return new(Stem(full), true, Queued(item), q);
            }
            // another quality than the stored clip's: the sweep re-makes it (after the change settles; this card first while
            // it keeps asking). Meanwhile the stored clip plays on.
            bool coming = SweepAsk(path, item, want, q);
            // a page asking for a quality nobody set (an old tab): a wider box still gets more, at the stored clip's quality
            if (!coming && full.W < want) Enqueue(path, item, want, full.Q);
            return new(Stem(full), true, coming || Queued(item), full.Q);
        }
        // a video no longer than the stand-in: its full clip is as quick to make as one
        if (src.Dur > 0 && src.Dur <= SHORT_SECONDS + 0.5)
        {
            var made = await MakeNow(path, item, stamp, want, q, full: true);
            return new(made == null ? null : Stem(made), made != null, false, made?.Q ?? 0);
        }
        // a library item's first full clip at least its Library card's width, whichever view asked (the playlist bar's small
        // box would otherwise make one the grid re-makes as soon as its card shows); the stand-in stays the asker's size
        Enqueue(path, item, Math.Max(want, LibraryCardWidth(path, src, q)), q);
        var stand = Best(mine.Where(c => !c.Full)) ?? await MakeNow(path, item, stamp, want, q, full: false);
        return new(stand == null ? null : Stem(stand), false, Queued(item), stand?.Q ?? 0);
    }

    // ---- GET /clip/qualities: what each quality costs, for Settings' card preview caption -------------------------------
    // fps: the encoder's cap; mb: the median full clip of that quality in this store (`measured`), else TypicalMb
    public sealed record QualityInfo(string Name, int Fps, double Mb, bool Measured);
    [ApiShape] public sealed record QualitiesAnswer(List<QualityInfo> Qualities);
    public static List<QualityInfo> Qualities()
    {
        var sizes = new List<long>[QUALITY.Length];
        for (int i = 0; i < sizes.Length; i++) sizes[i] = [];
        try
        {
            foreach (var f in Directory.EnumerateFiles(Dir, "*_full.mp4"))
                if (Parse(f) is { } c && c.Q < sizes.Length) try { sizes[c.Q].Add(new FileInfo(f).Length); } catch { }
        }
        catch { }
        return QUALITY.Select((x, i) =>
        {
            var s = sizes[i];
            if (s.Count == 0) return new QualityInfo(x.Name, x.Fps, x.TypicalMb, false);
            s.Sort();
            return new QualityInfo(x.Name, x.Fps, Math.Round(s[s.Count / 2] / 1048576.0, 2), true);
        }).ToList();
    }
    private static Clip? Best(IEnumerable<Clip> cs) => cs.OrderByDescending(c => c.Mtime).FirstOrDefault();

    // For each path, the widest clip this store holds of its current file (a full one before a stand-in of the same
    // width), or null, all from ONE read of the store: the quick switcher's list (SwitcherOps) names every video of the
    // library at every open, and a read a video would cost videos × clips directory entries. It plays what is already
    // made and never asks for one. Guard: scripts/test-switcher.sh § previews
    public static Func<string, string?> WidestFiles()
    {
        Dictionary<string, List<Clip>> byItem;
        try
        {
            byItem = Directory.EnumerateFiles(Dir, "*.mp4").Select(NameOnly).OfType<Clip>()
                .GroupBy(c => c.Item).ToDictionary(g => g.Key, g => g.ToList());
        }
        catch { byItem = new(); }
        return path =>
        {
            try
            {
                if (!byItem.TryGetValue(ItemId(path), out var cs)) return null;
                var fi = new FileInfo(path);
                if (!fi.Exists) return null;
                string stamp = StampOf(fi);
                var c = cs.Where(x => x.Stamp == stamp).OrderByDescending(x => x.W).ThenByDescending(x => x.Full).FirstOrDefault();
                return c == null ? null : Path.Combine(Dir, c.Name);
            }
            catch { return null; }
        };
    }
    private static string Stem(Clip c) => Path.GetFileNameWithoutExtension(c.Name);
    private static string NameFor(string item, string stamp, int w, int q, bool full) => $"{item}_{stamp}_{w}_{q}_{(full ? "full" : "short")}.mp4";

    // ---- encoding ---------------------------------------------------------------------------------------------------------
    // `lead`: the seconds cut from the start (Lead: a gif's fade-from-black). `background`: the queue's full clips, on few
    // threads (2 to decode, 1 to scale, 2 for x264). Left to itself ffmpeg runs one per core in every stage, and nice 19
    // doesn't keep that off the UI's cores: beside one the Library's scroll showed a new page state every ~49 ms instead of
    // every ~16 (median: shipped build, 24 cores, 144 Hz; ~269 ms instead of ~75 on bench-live-ui's 4x-slowed CPU); with
    // these caps ~21 and ~97. They make the queue ~2x slower; 1 thread a stage was 3.8x slower and barely smoother, 4 a
    // stage or x264 alone capped kept fewer frames. Guard: scripts/test-clip-sweep.sh case 10.
    private static List<string> Args(string src, string dst, int seconds, int w, int q, double lead, bool background = false)
    {
        var (_, fps, crf, _) = QUALITY[q];
        var ci = CultureInfo.InvariantCulture;
        string[] seek = lead > 0 ? ["-ss", lead.ToString("0.###", ci)] : [];
        string[] decode = background ? ["-filter_threads", "1", "-threads", "2"] : [], encode = background ? ["-threads", "2"] : [];
        return ["-nostdin", "-hide_banner", "-loglevel", "error", .. seek, .. decode, "-t", seconds.ToString(ci), "-i", src,
            "-map", "0:v:0", "-an", "-sn", "-dn", "-vf", $"scale={w.ToString(ci)}:-2",
            // -fpsmax caps a faster source without padding a slower one with duplicate frames (each one still a decode)
            "-fpsmax", fps.ToString(ci), "-c:v", "libx264", "-preset", "veryfast", "-crf", crf.ToString(ci), .. encode,
            // a keyframe every 4 s: a hand-over seeks into the clip mid-play (clipSource.ts), and a seek decodes from the last one
            "-g", (fps * 4).ToString(ci), "-pix_fmt", "yuv420p", "-movflags", "+faststart", "-f", "mp4", dst, "-y"];
    }

    // one ffmpeg; true when it wrote a non-empty file. `background`: under nice 19 + idle I/O (the full clips); else below
    // normal priority (the stand-ins a card waits for). Killed at `timeout` or on `ct`.
    private static bool Encode(List<string> args, string dst, bool background, TimeSpan timeout, CancellationToken ct, Action<Process>? started = null)
    {
        var psi = new ProcessStartInfo(background ? "nice" : "ffmpeg") { RedirectStandardError = true, RedirectStandardOutput = true, UseShellExecute = false };
        if (background) foreach (var a in new[] { "-n", "19", "ionice", "-c3", "ffmpeg" }) psi.ArgumentList.Add(a);
        foreach (var a in args) psi.ArgumentList.Add(a);
        Process p;
        try { if (ChildProcess.Start(psi) is not { } sp) return false; p = sp; } catch { return false; }
        using (p)
        {
            try
            {
                started?.Invoke(p);
                if (!background) try { p.PriorityClass = ProcessPriorityClass.BelowNormal; } catch { }
                // drain both pipes: a full stderr buffer blocks the child
                var e = p.StandardError.ReadToEndAsync();
                var o = p.StandardOutput.ReadToEndAsync();
                using var reg = ct.Register(() => { try { p.Kill(true); } catch { } });
                if (!p.WaitForExit((int)timeout.TotalMilliseconds)) { try { p.Kill(true); } catch { } p.WaitForExit(5000); return false; }
                try { Task.WaitAll([e, o], 5000); } catch { }
                if (p.ExitCode != 0) return false;
            }
            finally { ChildProcess.Ended(p); }
        }
        try { return new FileInfo(dst).Length > 0; } catch { return false; }
    }

    // `tmp` becomes `dst` unless `dst` appeared meanwhile (the same clip made by a card's request and the worker at once): a
    // card may be playing that one, and a file replaced under a playing <video> breaks it mid-play. False: it was there.
    private static bool Publish(string tmp, string dst)
    {
        lock (_doomLock)
        {
            // either way `dst` is the item's clip now: an earlier Superseded's timer must not take it
            _doomed.Remove(Path.GetFileName(dst));
            try { File.Move(tmp, dst, false); return true; }
            catch (IOException) when (File.Exists(dst)) { try { File.Delete(tmp); } catch { } return false; }
        }
    }

    // stand-ins (and the full clip of a video no longer than one) are made on the request: a card waits for them. A cap of
    // a quarter of the cores (2–4): x264 already threads each encode — measured on 24 cores, 8 stand-ins (10 s, 480 px):
    // 1 at a time 3.0 s, 2 2.1 s, 4 1.9 s, 6 2.0 s, 8 1.9 s; more at once only adds CPU contention
    private static readonly SemaphoreSlim _nowGate = new(Math.Clamp(Environment.ProcessorCount / 4, 2, 4));
    private static int _nowInFlight;
    private static readonly ConcurrentDictionary<string, Task<Clip?>> _making = new();
    private static Task<Clip?> MakeNow(string path, string item, string stamp, int w, int q, bool full)
    {
        var name = NameFor(item, stamp, w, q, full);
        return _making.GetOrAdd(name, _ => Task.Run(async () =>
        {
            Interlocked.Increment(ref _nowInFlight);
            await _nowGate.WaitAsync();
            try
            {
                var dst = Path.Combine(Dir, name);
                if (!File.Exists(dst))
                {
                    // its own temporary: the worker may encode the same clip at once (a short source's full clip, ahead of its card)
                    var tmp = dst + ".now.tmp";
                    // PERF: a scroll onto new cards makes several at once; below normal priority they yield to the UI's frames
                    if (Encode(Args(path, tmp, full ? CAP_SECONDS : SHORT_SECONDS, w, q, Lead(path, stamp, false)), tmp, false, TimeSpan.FromSeconds(60), CancellationToken.None))
                        Publish(tmp, dst);
                    else try { File.Delete(tmp); } catch { }
                }
                if (!File.Exists(dst)) return null;
                if (full) Superseded(item, name);
                PruneOutside();
                return Parse(dst);
            }
            finally { _nowGate.Release(); Interlocked.Decrement(ref _nowInFlight); _making.TryRemove(name, out Task<Clip?>? _); }
        }));
    }

    // ---- the background queue: full clips, upgrades, shrinks — one at a time ---------------------------------------------
    // One: x264 threads each encode (one 10 s, 480 px clip alone: ~0.38 s; two at once finish 8 in 2.1 s, not 1.5), so a
    // second worker would mostly take cores from the stand-ins a card is waiting for.
    private sealed class Job
    {
        public required string Path, Item;
        public int W, Q;
        public DateTime Asked;
        public bool Shrink;
        // the sweep's (W 0 = the stored clip's width carried over to Q's factor), of sweep generation Gen
        public bool Sweep;
        public int Gen;
        // the preview backfill's: one library item's missing previews (PreviewBackfill.cs)
        public PreviewBackfill.Todo? Backfill;
        public PreviewBackfill.Result BackfillResult = PreviewBackfill.Result.Stopped;
    }
    private static readonly object _lock = new();
    private static readonly Dictionary<string, Job> _jobs = new();
    private static readonly Dictionary<string, (DateTime At, string Stamp)> _failed = new(); // item|w|q → when, and the file's stamp then
    // not retried for an hour, while the file is the one that failed. Guard: scripts/test-clip-sweep.sh case 15
    private static bool FailedLately(string key, string path) =>
        _failed.TryGetValue(key, out var f) && DateTime.UtcNow - f.At < TimeSpan.FromHours(1) && f.Stamp == StampOf(new FileInfo(path));
    private static Job? _running;
    private static CancellationTokenSource? _runningCts;
    private static bool _idle;
    private static readonly SemaphoreSlim _wake = new(0);
    private static Task? _worker;

    private static bool Queued(string item) { lock (_lock) return (_jobs.TryGetValue(item, out var j) && !j.Shrink) || (_running is { Shrink: false } r && r.Item == item); }

    private static void Enqueue(string path, string item, int w, int q)
    {
        lock (_lock)
        {
            if (_running is { Shrink: false } r && r.Item == item && r.W >= w && r.Q >= q) { r.Asked = DateTime.UtcNow; return; }
            if (FailedLately($"{item}|{w}|{q}", path)) return;
            if (_jobs.TryGetValue(item, out var j) && !j.Shrink) { j.W = Math.Max(j.W, w); j.Q = Math.Max(j.Q, q); j.Asked = DateTime.UtcNow; }
            else _jobs[item] = new Job { Path = path, Item = item, W = w, Q = q, Asked = DateTime.UtcNow };
            _worker ??= Task.Run(Work);
            ReportLocked();
        }
        _wake.Release();
    }

    // POST /clip/shrink: the app went inactive (`idle`) with these boxes last seen off screen, or came back (`idle` false:
    // the queued shrinks go and a running one is stopped)
    public sealed record ShrinkItem(string Path, int W, int H, string Q);
    public static void SetIdle(bool idle, IEnumerable<ShrinkItem> items)
    {
        lock (_lock)
        {
            _idle = idle;
            foreach (var k in _jobs.Where(kv => kv.Value.Shrink).Select(kv => kv.Key).ToList()) _jobs.Remove(k);
            if (!idle) { if (_running is { Shrink: true }) _runningCts?.Cancel(); return; }
        }
        foreach (var it in items.Take(2000))
        {
            int q = ParseQuality(it.Q);
            if (q < 0 || !ApiSecurity.MediaAllowed(it.Path) || !File.Exists(it.Path)) continue;
            var fi = new FileInfo(it.Path);
            string item = ItemId(it.Path), stamp = StampOf(fi);
            var full = Best(ClipsOf(item).Where(c => c.Full && c.Stamp == stamp));
            var src = full == null ? null : Probe(it.Path, stamp);
            if (full == null || src == null) continue;
            // never below what the Library's cards need: the box the page names is the last any view asked for, the
            // playlist bar's small one included, and a grid clip shrunk to it is re-made card by card as the grid scrolls.
            // At the stored clip's own quality: a card off screen since before a quality change names the old one, and a
            // shrink to that would undo the sweep. Guard: test-clip-sweep.sh case 13.
            double f = FACTOR[full.Q] / FACTOR[q];
            int Own(int side) => Math.Clamp((int)Math.Round(side * f), 16, 8192);
            int want = Math.Max(TargetWidth(src, Own(it.W), Own(it.H)), LibraryCardWidth(it.Path, src, full.Q));
            if (full.W < 2 * want) continue;
            lock (_lock)
            {
                if (_jobs.ContainsKey(item) || _running?.Item == item) continue;
                _jobs[item] = new Job { Path = it.Path, Item = item, W = want, Q = full.Q, Asked = DateTime.UtcNow, Shrink = true };
                _worker ??= Task.Run(Work);
            }
        }
        _wake.Release();
    }

    private static Job? Pick()
    {
        lock (_lock)
        {
            if (_stopped) return null;
            var now = DateTime.UtcNow;
            foreach (var k in _jobs.Where(kv => !kv.Value.Shrink && now - kv.Value.Asked > ASK_WINDOW).Select(kv => kv.Key).ToList()) _jobs.Remove(k);
            // the card asked for most recently first: the one the user is looking at now; then the sweep; then the previews of
            // the cards nobody looks at yet (PreviewBackfill); shrinks last
            var j = _jobs.Values.Where(x => !x.Shrink).OrderByDescending(x => x.Asked).FirstOrDefault()
                    ?? NextSweep(now)
                    ?? NextBackfill(now)
                    ?? (_idle ? _jobs.Values.FirstOrDefault(x => x.Shrink) : null);
            if (j != null)
            {
                if (!j.Sweep && j.Backfill == null) _jobs.Remove(j.Item);
                _running = j;
                _runningCts = new CancellationTokenSource();
            }
            ReportLocked(); // the jobs nobody asked for any more are gone from the count
            return j;
        }
    }

    private static async Task Work()
    {
        // one owner of this queue at a time: a worker left running from the last quit lets go first (PreviewWorker.cs)
        if (!await PreviewWorker.TakeOverAsync()) return;
        while (true)
        {
            await _wake.WaitAsync(TimeSpan.FromSeconds(10));
            while (true)
            {
                // behind every stand-in, every still or gif a card waits for: a card on screen waits for those
                while (Volatile.Read(ref _nowInFlight) > 0 || ServerHost.CardWaits > 0) await Task.Delay(200);
                // the backfill's hold, looked at again on every round (a hold that ended resumes it within 10 s)
                if (PreviewBackfill.HasWork()) { PreviewBackfill.RefreshHold(); lock (_lock) ReportLocked(); }
                var j = Pick();
                if (j == null) break;
                try { Run(j, _runningCts!.Token); }
                catch (Exception e) { Console.WriteLine($"clips: {e.GetType().Name}: {e.Message}"); }
                finally
                {
                    lock (_lock)
                    {
                        // one more done (made, already right, gone or failed): of this sweep (a re-targeted one's doesn't
                        // count), or of the cards' own clips (a stopped one doesn't: its card asks again at the new quality)
                        bool stopped = _runningCts?.IsCancellationRequested == true;
                        _running = null; _runningCts?.Dispose(); _runningCts = null;
                        if (j.Backfill != null)
                        {
                            PreviewBackfill.Finished(j.Backfill, j.BackfillResult);
                            // a card that asked for these clips while they were made asked for what was just made: its
                            // own job would find it there and count once more ("n / N" rising as the grid scrolls). A card
                            // that needs one wider asks again (it polls while pending). Guard: test-clip-sweep.sh case 11.
                            if (j.BackfillResult == PreviewBackfill.Result.Done)
                                foreach (var (k, p) in new[] { (PreviewBackfill.Kind.Clip, j.Backfill.Video), (PreviewBackfill.Kind.GifClip, j.Backfill.Gif) })
                                    if ((j.Backfill.Kinds & k) != 0 && p != null && _jobs.TryGetValue(ItemId(p), out var own) && !own.Shrink && !own.Sweep)
                                        _jobs.Remove(own.Item);
                        }
                        else if (j.Sweep) { if (j.Gen == _gen) _swDone++; }
                        else if (!j.Shrink && !stopped && !BackfillHas(j.Path)) _ownDone++;
                        ReportLocked();
                    }
                }
            }
        }
    }

    private static void Run(Job j, CancellationToken ct)
    {
        if (j.Backfill != null) { j.BackfillResult = PreviewBackfill.Make(j.Backfill, ct); return; }
        var fi = new FileInfo(j.Path);
        if (!fi.Exists) return;
        var stamp = StampOf(fi);
        var src = Probe(j.Path, stamp);
        if (src == null) return;
        var stored = Best(ClipsOf(j.Item).Where(c => c.Full && c.Stamp == stamp));
        int w;
        if (j.Sweep)
        {
            // nothing to follow: gone, or made at this quality meanwhile (a card's own job)
            if (stored == null || stored.Q == j.Q) return;
            // as wide as the cards that asked need and the Library's cards (their box from the page: every library item's
            // clip at its card's width up front, never re-made card by card on the next scroll), else the stored width
            // carried over to the new quality's factor, to the nearest of WIDTHS: snapping up would ratchet (Low 320 → Mid
            // 480 → High 960 → Low 480); a card that needs more asks for it (Info)
            int need = Math.Max(j.W, LibraryCardWidth(j.Path, src, j.Q));
            w = need > 0 ? Math.Min(need, src.W & ~1) : SnapNear(src, stored.W * FACTOR[j.Q] / FACTOR[stored.Q]);
        }
        else
        {
            w = Math.Min(j.W, src.W & ~1);
            // a shrink queued before a sweep re-made the clip at another quality is void
            if (j.Shrink ? stored == null || stored.Q != j.Q || stored.W < 2 * w || ShrinkTooNarrow(j, src, w) : stored != null && stored.W >= w && stored.Q >= j.Q) return;
        }
        var name = NameFor(j.Item, stamp, w, j.Q, true);
        var dst = Path.Combine(Dir, name);
        var tmp = dst + ".tmp";
        var t0 = Stopwatch.StartNew();
        // a 5 min clip from a 4K source takes a few minutes niced on its few threads (Args); past this something is wrong
        bool encoded = Encode(Args(j.Path, tmp, CAP_SECONDS, w, j.Q, Lead(j.Path, stamp, true), true), tmp, true, TimeSpan.FromMinutes(20), ct);
        // the card box grew while it shrank: the stored clip stays
        if (encoded && j.Shrink && ShrinkTooNarrow(j, src, w)) { try { File.Delete(tmp); } catch { } return; }
        if (encoded)
        {
            lock (_doomLock) { _doomed.Remove(name); File.Move(tmp, dst, true); }
            WriteSrc(j.Item, j.Path);
            Console.WriteLine($"clips: {(j.Shrink ? "shrank" : j.Sweep ? "re-made" : "made")} {w} px {QUALITY[j.Q].Name} ({new FileInfo(dst).Length / 1024} KB, {t0.Elapsed.TotalSeconds:0.0} s) for {Path.GetFileName(j.Path)}");
            Superseded(j.Item, name);
            PruneOutside();
        }
        else
        {
            try { File.Delete(tmp); } catch { }
            if (!ct.IsCancellationRequested) lock (_lock) _failed[j.Sweep ? $"{j.Item}|sweep|{j.Q}" : $"{j.Item}|{j.W}|{j.Q}"] = (DateTime.UtcNow, stamp);
            else if (j.Sweep) Console.WriteLine($"clips: stopped re-making {Path.GetFileName(j.Path)} at {QUALITY[j.Q].Name}");
        }
    }

    // a shrink's width below what the Library's cards need now: their box grew since the app went inactive (a window resized
    // behind others), read again when the shrink starts and before it is published. Guard: test-clip-sweep.sh case 12.
    private static bool ShrinkTooNarrow(Job j, Src src, int w)
    {
        if (w >= LibraryCardWidth(j.Path, src, j.Q)) return false;
        Console.WriteLine($"clips: kept the clip of {Path.GetFileName(j.Path)}: its card needs more than {w} px now");
        return true;
    }

    // the next item of the preview backfill (null: none, or it waits: PreviewBackfill.RefreshHold), as a job of the quality
    // the setting names now (a change of it stops the job: Settle)
    private static Job? NextBackfill(DateTime now)
    {
        if (_settling || PreviewBackfill.Take() is not { } t) return null;
        return new Job { Path = t.Path, Item = ItemId(t.Video ?? t.Path), Q = _target >= 0 ? _target : 1, Asked = now, Backfill = t };
    }

    // ---- the queue handed to another process (PreviewWorker.cs: serve's stop, the detached worker's) --------------------
    private static bool _stopped;
    internal static string? StopReason;
    // work a detached worker would carry on after a quit: a quality change not yet followed (settling, or its list), the
    // previews made ahead of their cards (held or not: the worker waits the hold out too)
    internal static bool HasQueuedWork()
    {
        // a plan asked for (an import a moment before the quit) whose list isn't in yet
        if (PreviewBackfill.Planning) return true;
        lock (_lock)
            return (_settling && _pendingQ >= 0 && _pendingQ != _target) || _todo.Count > 0
                || _running is { Sweep: true } or { Backfill: not null } || PreviewBackfill.HasWork();
    }
    // nothing more starts, and the running encode stops (its half-made file deleted): another process makes it. Every other
    // tool this process runs (a card's own clip, which never sees the queue's token, a still, an ffprobe) ends too, and none
    // starts after this, whether or not there was work to hand off. Guard: scripts/test-backend-stop.sh "late", "probe".
    internal static void StopAll(string why)
    {
        lock (_lock) { _stopped = true; StopReason = why; _runningCts?.Cancel(); }
        ChildProcess.StopAll();
        _wake.Release();
    }
    // true once no job runs (StopAll first: no next one starts)
    internal static bool WaitStopped(TimeSpan max)
    {
        var sw = Stopwatch.StartNew();
        while (true)
        {
            lock (_lock) if (_running == null) return true;
            if (sw.Elapsed >= max) return false;
            Thread.Sleep(50);
        }
    }
    // nothing queued, running, settling or being planned
    internal static bool IsIdle()
    {
        if (PreviewBackfill.Planning) return false;
        lock (_lock)
            return !_settling && _todo.Count == 0 && _running == null && !_jobs.Values.Any(j => !j.Shrink) && !PreviewBackfill.HasWork();
    }

    // PreviewBackfill planned (or the page said what is on screen): count it, and start the worker
    internal static void Wake()
    {
        lock (_lock) { ReportLocked(); _worker ??= Task.Run(Work); }
        _wake.Release();
    }

    // every item's newest full clip as `<item>_<stamp>` → its width and quality (one listing of the folder)
    internal static Dictionary<string, (int W, int Q)> FullClips() =>
        SafeFiles("*_full.mp4").Select(Parse).OfType<Clip>().GroupBy(c => c.Item + "_" + c.Stamp)
            .ToDictionary(g => g.Key, g => Best(g) is { } c ? (c.W, c.Q) : default, StringComparer.Ordinal);
    // The backfill's test (PreviewBackfill.Missing): `path` has no full clip for its current file, or one of quality q
    // narrower than a card box of boxW × boxH device px needs at q (the box grew: a wider window, a smaller zoom; a clip
    // shrunk below it). One of another quality is the sweep's. So every card's re-make is known for the whole library at
    // once, never found card by card as the grid scrolls. Guard: scripts/test-clip-sweep.sh case 11.
    internal static bool NeedsCardClip(string path, Dictionary<string, (int W, int Q)> clips, int boxW, int boxH, int q)
    {
        FileInfo fi;
        try { fi = new FileInfo(path); if (!fi.Exists) return false; } catch { return false; }
        string stamp = StampOf(fi);
        if (!clips.TryGetValue(ItemId(path) + "_" + stamp, out var c)) return true;
        if (c.Q != q || Probe(path, stamp) is not { } src) return false;
        return c.W < CardWidth(src, boxW, boxH, q);
    }

    // The backfill's clip for a card of w × h device pixels (before the quality's factor) at quality q, when the item has no
    // full clip yet or a narrower one of q: the same clip a card on screen would get (Info), made on this worker at once (no
    // stand-in first).
    // Later: its size couldn't be read now (`again`: when it is next worth a try)
    internal enum BackfillClip { Made, Had, Failed, Stopped, Later }
    internal static BackfillClip MakeBackfillClip(string path, int boxW, int boxH, int q, CancellationToken ct, out DateTime again)
    {
        again = default;
        var fi = new FileInfo(path);
        if (!fi.Exists) return BackfillClip.Had; // gone meanwhile: nothing to make
        Directory.CreateDirectory(Dir);
        string item = ItemId(path), stamp = StampOf(fi);
        var had = Best(ClipsOf(item).Where(c => c.Full && c.Stamp == stamp));
        var probed = ProbeOf(path, stamp);
        if (probed.Src is not { } src)
        {
            if (had != null) return BackfillClip.Had;
            if (probed.Again is not { } at) return BackfillClip.Failed;
            again = at;
            return BackfillClip.Later;
        }
        int w = CardWidth(src, boxW, boxH, q);
        // a card's own job made it meanwhile, or it is another quality's (the sweep re-makes it, at the cards' width)
        if (had != null && (had.Q != q || had.W >= w)) return BackfillClip.Had;
        var name = NameFor(item, stamp, w, q, true);
        var dst = Path.Combine(Dir, name);
        var tmp = dst + ".tmp";
        var t0 = Stopwatch.StartNew();
        if (!Encode(Args(path, tmp, CAP_SECONDS, w, q, Lead(path, stamp, true), true), tmp, true, TimeSpan.FromMinutes(20), ct))
        {
            try { File.Delete(tmp); } catch { }
            return ct.IsCancellationRequested ? BackfillClip.Stopped : BackfillClip.Failed;
        }
        WriteSrc(item, path); // before the clip: an app starting now deletes a clip with no source named (Sweep)
        if (!Publish(tmp, dst))
        {
            // the item had this very clip within its grace (shrunk, then its card grew back): it is the item's clip again,
            // the newest (Best), and the narrower one goes; the file itself stays as it was (a card may still play it)
            try { File.SetLastWriteTimeUtc(dst, DateTime.UtcNow); } catch { }
            Superseded(item, name);
            return BackfillClip.Had;
        }
        WriteSrc(item, path);
        Console.WriteLine($"clips: made {w} px {QUALITY[q].Name} ({new FileInfo(dst).Length / 1024} KB, {t0.Elapsed.TotalSeconds:0.0} s) for {Path.GetFileName(path)} ahead of its card");
        Superseded(item, name);
        return BackfillClip.Made;
    }

    // `keep` is the item's clip now: every other file of the item goes after GRACE (a card still playing one hands over to
    // the new clip first — clipSource.ts asks again every few seconds). A timer deletes names, and a name can come back: the
    // quality changed back within GRACE (Low → Mid → Low) re-makes a clip under the very name the earlier change doomed
    // (same item, width and quality), and that change's timer would delete the new clip, leaving the item at the other
    // quality (swept again: "Making Low previews" over the cards' own work) or with no clip at all. So a name made or kept
    // again leaves `_doomed` (under `_doomLock` with the rename that makes it), and a timer deletes only the names its own
    // call still dooms. Guard: scripts/test-clip-sweep.sh case 9; --probe probe-libops.js libops:backfill.
    private static readonly object _doomLock = new();
    private static readonly Dictionary<string, long> _doomed = new();
    private static long _doomSeq;
    private static void Superseded(string item, string keep)
    {
        long seq;
        List<string> old;
        lock (_doomLock)
        {
            _doomed.Remove(keep);
            old = ClipsOf(item).Select(c => c.Name).Where(n => n != keep).ToList();
            if (old.Count == 0) return;
            seq = ++_doomSeq;
            foreach (var n in old) _doomed[n] = seq;
        }
        _ = Task.Delay(GRACE).ContinueWith(_ =>
        {
            lock (_doomLock)
                foreach (var n in old)
                    if (_doomed.TryGetValue(n, out var s) && s == seq) { _doomed.Remove(n); Delete(n); }
        });
    }

    // ---- the library follows "Video preview quality" ---------------------------------------------------------------------
    // A user who picks Low wants the disk and decode savings, one who picks High the better picture, so a change reaches every
    // clip of the library, up and down (docs/decisions.md § "Play every on-screen video preview, each as a small clip"):
    //   - it settles for SETTLE first: flipping through Low / Mid / High starts nothing; each change restarts the wait.
    //   - and waits while the UI holds it (HoldSweep: the Settings tab is showing, where the choice is still being made);
    //     leaving Settings releases it (RELEASE later). The hold is a lease (HOLD_LEASE, renewed by the UI), so a closed or
    //     crashed window can't keep the library at the old quality.
    //   - then the sweep re-makes, on the background queue above (one at a time, nice 19 / idle I/O, behind every stand-in
    //     and every card's own job), each library item whose full clip is another quality: first the items a card asked
    //     about within ASK_WINDOW (a card on screen keeps asking while `pending`, clipSource.ts: that is the UI saying what
    //     is visible), the latest first; then the page's order, as the preview backfill takes it (PreviewBackfill.PageRank:
    //     the sidebar's item, the cards on screen, the Library's order); then the rest, the most recently played first.
    //     Every item with a clip is in the list from the start, on screen or not: a card that scrolls past only moves its
    //     item up, never adds to the count. The items with no clip yet are the preview backfill's, made at the quality
    //     the setting names when it reaches them, in the same count (§ the top bar's line).
    //   - the old clip goes GRACE after the new one exists (Superseded); the wallpaper's own file is only ever read.
    //   - a newer change re-targets it: a running encode of another quality is killed, the list is taken again.
    //   - a restart resumes it: the clips on disk are its state (ResumeSweep reads the setting and settles). Between a
    //     quit and the next start a detached worker carries it on (PreviewWorker.cs).
    // Progress: LibraryOps "clips" (the top bar's line, § the background queue as one operation). Guard:
    // scripts/test-clip-sweep.sh; matrix clip:size.
    private static readonly double[] FACTOR = [0.75, 1, 1.5]; // the box factor of each quality: clipSource.ts QUALITY_FACTOR
    private static readonly TimeSpan SETTLE = EnvMs("LIASCAPE_CLIP_SETTLE_MS", 4000);
    private static readonly TimeSpan RELEASE = EnvMs("LIASCAPE_CLIP_RELEASE_MS", 1000);
    private static readonly TimeSpan HOLD_LEASE = EnvMs("LIASCAPE_CLIP_HOLD_MS", 60000);
    private static DateTime _holdUntil;
    private static int _target = -1, _pendingQ = -1, _gen, _swDone, _swTotal, _armSeq;
    private static bool _settling;
    private static DateTime _checkedAt;
    private static readonly List<(string Item, string Path)> _todo = new();
    private static readonly Dictionary<string, (string Path, int W, DateTime Asked)> _seen = new();
    private static Timer? _settleTimer;
    private static readonly object _settleRun = new();

    // POST /settings changed it (cheap: the work runs once it settles)
    public static void QualityChanged(string quality)
    {
        int q = ParseQuality(quality);
        if (q < 0) return;
        lock (_lock) { _pendingQ = q; ArmSettle(); ReportLocked(); }
    }
    // POST /clip/sweep-hold: the Settings tab shows (renewed while it does) or was left
    public static void HoldSweep(bool hold)
    {
        lock (_lock)
        {
            _holdUntil = hold ? DateTime.UtcNow + HOLD_LEASE : default;
            if (!hold && _settling) _settleTimer?.Change(RELEASE, Timeout.InfiniteTimeSpan);
        }
    }
    internal static bool SweepHeld { get { lock (_lock) return DateTime.UtcNow < _holdUntil; } }
    // at start-up: whatever a sweep left undone before the restart
    public static void ResumeSweep()
    {
        try { QualityChanged(SettingsService.Load().VideoPreviewQuality); } catch (Exception e) { Console.WriteLine($"clips: can't read the quality: {e.Message}"); }
    }
    private static void ArmSettle()
    {
        _settling = true;
        _armSeq++;
        _settleTimer ??= new Timer(_ => { try { Settle(); } catch (Exception e) { Console.WriteLine($"clips: sweep failed: {e.Message}"); } });
        _settleTimer.Change(SETTLE, Timeout.InfiniteTimeSpan);
    }

    // a card asks for quality q while its item's full clip is another one: true when the sweep is heading for q (the item
    // is in its list, and first while the card keeps asking). `want` 0: the asker's box doesn't size the clip.
    private static bool SweepAsk(string path, string item, int want, int q)
    {
        lock (_lock)
        {
            var now = DateTime.UtcNow;
            if (_settling ? q != _pendingQ : q != _target)
            {
                // the setting may have changed without POST /settings (another process wrote it): look, at most twice a minute
                if (!_settling && now - _checkedAt > TimeSpan.FromSeconds(30))
                {
                    _checkedAt = now;
                    _ = Task.Run(() => { try { var s = ParseQuality(SettingsService.Load().VideoPreviewQuality); if (s >= 0 && s != Volatile.Read(ref _target)) QualityChanged(QUALITY[s].Name); } catch { } });
                }
                return false;
            }
            _seen[item] = _seen.TryGetValue(item, out var s0) && now - s0.Asked < ASK_WINDOW ? (path, Math.Max(s0.W, want), now) : (path, want, now);
            // an item the list doesn't hold (its clip made at another quality since, an item outside the library on screen)
            if (!_settling && !_todo.Any(t => t.Item == item) && !(_running is { Sweep: true } r && r.Item == item))
            {
                if (FailedLately($"{item}|sweep|{q}", path)) return false;
                _todo.Add((item, path)); _swTotal++;
                ReportLocked();
                _worker ??= Task.Run(Work);
                _wake.Release();
            }
            return true;
        }
    }

    private static Job? NextSweep(DateTime now)
    {
        if (_settling || _todo.Count == 0 || _target < 0) return null;
        foreach (var k in _seen.Where(kv => now - kv.Value.Asked > ASK_WINDOW).Select(kv => kv.Key).ToList()) _seen.Remove(k);
        // what a card asked about lately, the latest first: it's on screen
        int at = -1; DateTime latest = default;
        for (int i = 0; i < _todo.Count; i++)
            if (_seen.TryGetValue(_todo[i].Item, out var s) && s.Asked > latest) { latest = s.Asked; at = i; }
        // else the page's order: the sidebar's item, the cards on screen, the Library's order; the rest as listed
        if (at < 0)
        {
            int best = int.MaxValue; at = 0;
            for (int i = 0; i < _todo.Count && best > 0; i++)
                if (PreviewBackfill.PageRank(_todo[i].Path) is var r && r < best) { best = r; at = i; }
        }
        var (item, path) = _todo[at];
        _todo.RemoveAt(at);
        int w = _seen.TryGetValue(item, out var seen) ? seen.W : 0;
        return new Job { Path = path, Item = item, W = w, Q = _target, Asked = now, Sweep = true, Gen = _gen };
    }

    private static void Settle()
    {
        lock (_settleRun)
        {
            int seq, q;
            lock (_lock)
            {
                // held: look again when the lease runs out (a release re-arms it sooner)
                var left = _holdUntil - DateTime.UtcNow;
                if (left > TimeSpan.Zero) { _settleTimer?.Change(left + TimeSpan.FromMilliseconds(50), Timeout.InfiniteTimeSpan); return; }
                seq = _armSeq;
            }
            try { q = ParseQuality(SettingsService.Load().VideoPreviewQuality); } catch { q = -1; }
            if (q < 0) lock (_lock) q = _pendingQ >= 0 ? _pendingQ : 1;
            bool same;
            lock (_lock) same = q == _target;
            var todo = same ? null : Mismatched(q);
            lock (_lock)
            {
                // a change that landed meanwhile settles again (its timer is armed)
                if (seq == _armSeq) { _settling = false; _pendingQ = -1; }
                if (todo != null)
                {
                    bool first = _target < 0;
                    _target = q; _gen++;
                    _todo.Clear(); _todo.AddRange(todo);
                    _swDone = 0; _swTotal = todo.Count;
                    // what the queue would make at another quality: nobody asks for it any more
                    foreach (var k in _jobs.Where(kv => !kv.Value.Shrink && kv.Value.Q != q).Select(kv => kv.Key).ToList()) _jobs.Remove(k);
                    if (_running is { Shrink: false } r && r.Q != q)
                    {
                        Console.WriteLine($"clips: stopping a {QUALITY[r.Q].Name} encode of {System.IO.Path.GetFileName(r.Path)}");
                        _runningCts?.Cancel();
                    }
                    if (!first || todo.Count > 0) Console.WriteLine($"clips: the library follows {QUALITY[q].Name}: {todo.Count} clip(s) to re-make");
                }
                ReportLocked();
                _worker ??= Task.Run(Work);
            }
            _wake.Release();
        }
    }

    // the library items whose full clip is another quality than q, the most recently played first
    private static List<(string Item, string Path)> Mismatched(int q)
    {
        var lib = LibraryStore.Root.TrimEnd('/') + "/";
        var byItem = SafeFiles("*_full.mp4").Select(Parse).OfType<Clip>().GroupBy(c => c.Item).ToDictionary(g => g.Key, g => g.ToList());
        var list = new List<(string Item, string Path, DateTime Used)>();
        foreach (var (item, clips) in byItem)
        {
            if (ReadSrc(item) is not { } path || !path.StartsWith(lib, StringComparison.Ordinal)) continue;
            var fi = new FileInfo(path);
            if (!fi.Exists) continue;
            var stamp = StampOf(fi);
            var full = Best(clips.Where(c => c.Stamp == stamp));
            if (full == null || full.Q == q) continue;
            DateTime used; try { used = File.GetLastAccessTimeUtc(Path.Combine(Dir, full.Name)); } catch { used = default; }
            list.Add((item, path, used));
        }
        return list.OrderByDescending(x => x.Used).Select(x => (x.Item, x.Path)).ToList();
    }

    // ---- the top bar's line: the background queue as one operation ---------------------------------------------------------
    // One queue, one operation, "clips": the sweep's re-makes and the cards' own clips (first full clips, wider ones) share
    // the worker, and every encode counts once, in the sweep's count (a Sweep job) or the cards'. One id for all of it,
    // because a page shows a new id only after a moment (app/ui/src/components/libraryOps.ts): handing the work from one id
    // to another would end one line and start another for the same queue. What it is doing is the phase:
    //   - a quality (low | mid | high, "Making Low previews") from a change of "Video preview quality" on: while the change
    //     settles (the cards' clips asked meanwhile are that change's first), while the sweep runs, and after it until the
    //     queue drains. The sweep's count joins once its list is taken; the total never drops back when its part ends first.
    //   - make ("Making previews"): no change about, the cards' own clips once two items wait at once (a library page opened
    //     on items without a clip: a minute of encoding with no other sign). One clip, for one card, stays silent.
    // Shown from then until the queue drains, counted from the queue's last empty moment: done = what finished, total = done +
    // what is queued or running (a card that left the screen, its job dropped after ASK_WINDOW, takes its clip out).
    // A card's own job for a clip the preview backfill holds counts once, there: the backfill makes it (or finds it made)
    // whether the card stays or not, so a page scrolling past cards with no clip yet never moves the total.
    // Guard: scripts/test-clip-sweep.sh (cases 2, 7, 8, 10); --probe probe-libops.js.
    private static int _ownDone, _phaseQ = -1;
    private static bool _ownBatch, _sweepShown;
    // under _lock: the backfill will make this clip (queued there, or making it now)
    private static bool BackfillHas(string path) =>
        (_running is { Backfill: { } t } && (t.Video == path || t.Gif == path)) || PreviewBackfill.HoldsClipOf(path);
    private static void ReportLocked()
    {
        int own = _jobs.Values.Count(j => !j.Shrink && !BackfillHas(j.Path)), items = own;
        if (_running is { Shrink: false, Sweep: false, Backfill: null } r && !BackfillHas(r.Path)) { own++; if (!_jobs.ContainsKey(r.Item)) items++; }
        // the backfill's items count with the cards' own (phase make): left (none while it waits) + the one running
        var (bfLeft, bfDone) = PreviewBackfill.Counts();
        int bf = bfLeft + (_running is { Backfill: not null } ? 1 : 0);
        items += bf;
        bool sweep = _target >= 0 && (_todo.Count > 0 || _running is { Sweep: true });
        // a change of the setting waiting to settle (not a flip back to the quality the library already follows)
        bool change = _target >= 0 && _settling && _pendingQ >= 0 && _pendingQ != _target;
        _sweepShown = sweep || (_sweepShown && own + bf > 0);
        if (own == 0 && bf == 0 && !_sweepShown && !change) { _ownDone = 0; _ownBatch = false; PreviewBackfill.ResetDone(); bfDone = 0; }
        if (items > 1) _ownBatch = true;
        _phaseQ = change ? _pendingQ : _sweepShown || (_ownBatch && _phaseQ >= 0) ? _target : -1;
        if (!_sweepShown && !_ownBatch) { LibraryOps.End("clips"); return; }
        int done = _ownDone + bfDone + (_sweepShown ? _swDone : 0), total = _ownDone + own + bfDone + bf + (_sweepShown ? Math.Max(_swTotal, _swDone) : 0);
        LibraryOps.Set("clips", _phaseQ >= 0 ? QUALITY[_phaseQ].Name : "make", done, total);
    }

    // ---- removal: with the library item, and the start-up sweep ----------------------------------------------------------
    // every clip whose source lies at or under `path` (an item's folder, a scene's, the whole library)
    public static void ForgetUnder(string path)
    {
        if (string.IsNullOrEmpty(path) || !Directory.Exists(Dir)) return;
        var root = path.TrimEnd('/');
        foreach (var srcFile in SafeFiles("*.src"))
        {
            var item = Path.GetFileNameWithoutExtension(srcFile);
            var src = ReadSrc(item);
            if (src == null || !(src == root || src.StartsWith(root + "/", StringComparison.Ordinal))) continue;
            ForgetItem(item);
        }
    }
    private static void ForgetItem(string item)
    {
        foreach (var c in ClipsOf(item)) Delete(c.Name);
        try { File.Delete(SrcFile(item)); } catch { }
    }
    private static string[] SafeFiles(string pattern) { try { return Directory.GetFiles(Dir, pattern); } catch { return []; } }

    // At start-up: what no card can ask for any more goes — encodes a dead process left unfinished, the older layout's clips, the clips of a
    // source that is gone (an item trashed or deleted while the backend was down) or changed, every clip but the newest
    // full one of an item (and its stand-in once it has one). A source that is only away keeps its clips.
    public static void Sweep()
    {
        if (!Directory.Exists(Dir)) return;
        var byItem = new Dictionary<string, List<Clip>>();
        foreach (var f in SafeFiles("*"))
        {
            var name = Path.GetFileName(f);
            if (name.EndsWith(".src", StringComparison.Ordinal)) { byItem.TryAdd(name[..^4], []); continue; }
            var c = Parse(f);
            if (c == null) { if (!BeingWritten(f)) try { File.Delete(f); } catch { } continue; }
            if (!byItem.TryGetValue(c.Item, out var l)) byItem[c.Item] = l = [];
            l.Add(c);
        }
        foreach (var (item, clips) in byItem)
        {
            var src = ReadSrc(item);
            if (src == null) { ForgetItem(item); continue; }
            if (!File.Exists(src)) { if (!Away(src)) ForgetItem(item); continue; }
            var stamp = StampOf(new FileInfo(src));
            var cur = clips.Where(c => c.Stamp == stamp).ToList();
            var keep = Best(cur.Where(c => c.Full)) ?? Best(cur);
            foreach (var c in clips) if (c != keep) Delete(c.Name);
            if (keep == null) try { File.Delete(SrcFile(item)); } catch { }
        }
        PruneOutside();
    }

    // A temporary someone writes to: this process's own, or the detached worker's, which goes on until this start has stopped
    // it (PreviewWorker.TakeOverAsync); its encode without its file would fail, and be remembered as the video's own failure.
    // ffmpeg writes every few seconds, so one untouched for TMP_IDLE was left by a process that is gone.
    // Guard: scripts/test-clip-sweep.sh case 16
    private static readonly TimeSpan TMP_IDLE = TimeSpan.FromMinutes(5);
    private static bool BeingWritten(string file)
    {
        try { return file.EndsWith(".tmp", StringComparison.Ordinal) && DateTime.UtcNow - File.GetLastWriteTimeUtc(file) < TMP_IDLE; }
        catch { return true; }
    }

    // A missing file the library still has: its link, or its item's, leads to a drive that isn't mounted (yet, at login), or the
    // whole library is on one. Its clips are hours of encoding, and the card asks for them again once the drive is back.
    // Guard: scripts/test-clip-sweep.sh case 14
    private static bool Away(string src) =>
        LibraryStore.Locate(src) is { } loc
        && (LibraryService.IsSymlink(src) || (!Directory.Exists(LibraryStore.ItemDir(loc)) && LibraryStore.Removed([src]).Count == 0));

    // the size cap for clips of items outside the library: the least recently played go first
    private static int _pruning;
    private static void PruneOutside()
    {
        if (Interlocked.Exchange(ref _pruning, 1) == 1) return;
        try
        {
            var lib = LibraryStore.Root.TrimEnd('/') + "/";
            var outside = new List<FileInfo>();
            foreach (var srcFile in SafeFiles("*.src"))
            {
                var item = Path.GetFileNameWithoutExtension(srcFile);
                if (ReadSrc(item) is string s && s.StartsWith(lib, StringComparison.Ordinal)) continue;
                outside.AddRange(ClipsOf(item).Select(c => new FileInfo(Path.Combine(Dir, c.Name))));
            }
            long total = 0;
            foreach (var f in outside.OrderByDescending(f => f.LastAccessTimeUtc))
            {
                total += f.Length;
                if (total > OUTSIDE_CAP) try { f.Delete(); } catch { }
            }
        }
        catch { }
        finally { Volatile.Write(ref _pruning, 0); }
    }

    // ---- the bytes ----------------------------------------------------------------------------------------------------------
    private static IResult Bytes(HttpRequest req, string file)
    {
        long len = new FileInfo(file).Length;
        var range = req.Headers.Range.ToString();
        if (range.Length == 0) return new FileRange(file, 0, len - 1, len, false);
        var m = RangeRe.Match(range);
        if (!m.Success || (m.Groups[1].Length == 0 && m.Groups[2].Length == 0)) return new FileRange(file, 0, len - 1, len, false);
        long start, end = len - 1;
        if (m.Groups[1].Length == 0) start = Math.Max(0, len - long.Parse(m.Groups[2].Value, CultureInfo.InvariantCulture));
        else
        {
            start = long.Parse(m.Groups[1].Value, CultureInfo.InvariantCulture);
            if (m.Groups[2].Length > 0) end = Math.Min(end, long.Parse(m.Groups[2].Value, CultureInfo.InvariantCulture));
        }
        if (start >= len || start > end) return new FileRange(file, -1, -1, len, true);
        return new FileRange(file, start, Math.Min(end, start + CHUNK - 1), len, true);
    }

    private sealed class FileRange(string file, long start, long end, long len, bool partial) : IResult
    {
        public async Task ExecuteAsync(HttpContext ctx)
        {
            var res = ctx.Response;
            res.Headers.AcceptRanges = "bytes";
            if (start < 0) { res.StatusCode = 416; res.Headers.ContentRange = $"bytes */{len}"; return; }
            res.StatusCode = partial ? 206 : 200;
            res.ContentType = "video/mp4";
            res.ContentLength = end - start + 1;
            if (partial) res.Headers.ContentRange = $"bytes {start}-{end}/{len}";
            try { await res.SendFileAsync(file, start, end - start + 1, ctx.RequestAborted); }
            catch (OperationCanceledException) { }
            catch (FileNotFoundException) { ctx.Abort(); }
        }
    }
}
