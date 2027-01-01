using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.IO;
using System.Linq;
using System.Net;
using System.Net.Http;
using System.Net.WebSockets;
using System.Text.Json;
using System.Text.Json.Serialization;
using System.Text.RegularExpressions;
using System.Threading;
using System.Threading.Tasks;
using Liascape.Helpers;
using Liascape.Models;
using Liascape.Services;
using Microsoft.AspNetCore.Builder;
using Microsoft.AspNetCore.Hosting;
using Microsoft.AspNetCore.Http;
using Microsoft.AspNetCore.StaticFiles;
using Microsoft.Extensions.DependencyInjection;
using Microsoft.Extensions.Hosting;
using Microsoft.Extensions.Logging;

namespace Liascape.Web;

// API: headless backend for the Electron/React UI. Loopback-only minimal API + WS /events +
// image proxy. Endpoints are thin wrappers over the existing Helpers/Services/Scrapers — no
// business logic lives here (it sits in AppOps / SteamOps / the Helpers).
public static class ServerHost
{
    private const string FirefoxUA =
        "Mozilla/5.0 (X11; Linux x86_64; rv:150.0) Gecko/20100101 Firefox/150.0";


    // remote thumbnails / gifs the page names (/img, /anim, /still): public addresses only (ApiSecurity.PublicOnlyHttp)
    private static readonly HttpClient Http = ApiSecurity.PublicOnlyHttp(TimeSpan.FromSeconds(30), loopbackToo: ApiSecurity.MediaLoopbackForTests);
    // the provider's table lacks Matroska: an .mkv (an import keeps its own extension, Helpers/ImportService.cs) would go out
    // as application/octet-stream. Guard: scripts/test-item-actions.sh "/media serves each as its own type"
    private static readonly FileExtensionContentTypeProvider Mime = new() { Mappings = { [".mkv"] = "video/x-matroska" } };

    private static string ConfigDir => AppDirs.Config;

    public static void Run(string[] args)
    {
        // this process owns the preview queue (a CLI run with no backend never does); before the listener starts, since
        // the first /previews/seen starts the queue's worker, and a worker started unclaimed never runs again
        PreviewWorker.Claim();
        // The content root is the backend's own folder, never the working directory: the host watches its content root
        // for appsettings changes with a recursive inotify watcher, so an app started from "/" or $HOME (a desktop launch)
        // walked and watched that whole tree at every start. Nothing here reads appsettings or the content root.
        var builder = WebApplication.CreateBuilder(new WebApplicationOptions { Args = args, ContentRootPath = AppContext.BaseDirectory });
        builder.Logging.ClearProviders();
        // How long a SIGTERM waits for open requests before Kestrel cuts them (the default 30 s). A service manager kills
        // after its own stop timeout (systemd's often 10 s), and an open response can stay open for good: a paused
        // <video>'s /media download stops reading. Every request is safe to cut here; the WebSocket closes itself (/events).
        // Guard: scripts/test-backend-stop.sh "media".
        builder.Services.Configure<HostOptions>(o => o.ShutdownTimeout = TimeSpan.FromSeconds(2));
        // LIASCAPE_PORT pins the port (dev: dotnet-watch restarts keep the same port → the open UI survives);
        // otherwise bind a random free port. The media listener is the next port (ApiSecurity.PickPorts).
        var fixedPort = int.TryParse(Environment.GetEnvironmentVariable("LIASCAPE_PORT"), out var lp) ? lp : 0;
        var (apiPort, mediaPort) = ApiSecurity.PickPorts(fixedPort);
        builder.WebHost.ConfigureKestrel(o => { o.Listen(IPAddress.Loopback, apiPort); o.Listen(IPAddress.Loopback, mediaPort); });
        var app = builder.Build();

        // Local API security (.claude/rules/backend/api.md § Security):
        // the token, the Host check and the origin rule, ahead of everything — the error handler below included, so a refusal
        // never runs an endpoint. The static UI (LIASCAPE_UI_DIR) needs no token: its page gets one from its URL (main.js).
        var uiDir = Environment.GetEnvironmentVariable("LIASCAPE_UI_DIR");
        Microsoft.Extensions.FileProviders.PhysicalFileProvider? uiFiles =
            !string.IsNullOrEmpty(uiDir) && Directory.Exists(uiDir) ? new(Path.GetFullPath(uiDir)) : null;
        ApiSecurity.InitToken();
        ApiSecurity.InitOrigins(servesUi: uiFiles != null);
        app.Use((ctx, next) => ApiSecurity.Guard(ctx, () => next(ctx), uiFiles));
        // An endpoint that THROWS must still answer as itself (else the UI shows only "Failed to fetch"). Unhandled, Kestrel
        // answers a bare 500 with the response's headers reset — CORS's
        // Access-Control-Allow-Origin included — so a UI on another origin (Vite :5173 in dev) gets a network error instead of the
        // reason, and with the loggers cleared above nothing was written anywhere. Here: logged, and a JSON {error} 500 written
        // over the same response (the CORS header stays), which the UI shows word for word (api/client.ts jpost).
        app.Use(async (ctx, next) =>
        {
            try { await next(ctx); }
            catch (OperationCanceledException) when (ctx.RequestAborted.IsCancellationRequested) { /* the page went away */ }
            catch (Exception e)
            {
                Console.WriteLine($"error: {ctx.Request.Method} {ctx.Request.Path}: {e.GetType().Name}: {e.Message}");
                if (ctx.Response.HasStarted) return;
                ctx.Response.StatusCode = e is SteamCooldownException ? 429 : 500;
                await ctx.Response.WriteAsJsonAsync(e is SteamCooldownException cd ? cd.Body : new ErrorAnswer(e.Message));
            }
        });
        app.UseWebSockets();
        EventBus.WirePlayer();
        // Steam's cooldown started, grew or ended: every page's notice counts down to the backend's end (or leaves), and what
        // it skipped reloads. Guard: scripts/test-workshop-social.sh § 4 "the cooldown's state and events"
        SteamGate.Changed += SteamOps.CooldownChanged;

        // Serve the built React UI same-origin (so the client uses relative paths, no CORS).
        // LIASCAPE_UI_DIR points at app/ui/dist (dev) or the bundled wwwroot (packaged).
        if (uiFiles != null)
        {
            app.UseDefaultFiles(new DefaultFilesOptions { FileProvider = uiFiles });
            app.UseStaticFiles(new StaticFileOptions { FileProvider = uiFiles });
        }

        MapEndpoints(app);

        LibraryTrash.Mend(start: true); // before a page's library read or a background pass gives a wallpaper whose restore was cut short a new entry, or an import cut off (below) takes a deleted one for its own
        PendingImports.Load(); // before a page can list the library: what an import cut off left half-made isn't in it
        // The user's mute outlives the app: without it every wallpaper played from here on would sound again. As late as can be:
        // until the port is open a toggle by key or tray runs in a process of its own, and only its file tells of it. Nothing
        // above plays or asks for the mute. Guard: scripts/test-tray.sh § mute
        PlayerHelper.LoadUserMuteState();
        app.Start();
        var port = apiPort;
        Directory.CreateDirectory(ConfigDir);
        // after serve.token (InitToken, before Start): a client that sees the port finds the token too
        AtomicFile.WriteAllText(Path.Combine(ConfigDir, "serve.port"), port.ToString()); // Electron reads this (whole or not at all)
        Console.WriteLine($"liascape serve listening on 127.0.0.1:{port} (media 127.0.0.1:{mediaPort}), .NET {Environment.Version}");

        // A session an older build left running (its daemons, its wallpaper processes) would stay beside liascape-player:
        // stop it, and once the program mirror is seeded below, replay the session on the player.
        int legacyReaped = LegacyTakeover.Run();
        // every player process the backend meets builds the library's newest scenes ahead (before anything asks it)
        ScenePrewarmOps.Watch();
        // a player left running by an older build (it outlives the backend) restarts onto the current one
        Liascape.Player.LiascapePlayerMedia.StartUpgradeWatch();
        // the rotation is the player's program: the mirror is seeded from it (it never stopped)
        Liascape.Player.LiascapePlayerProgram.Startup();
        // the player's outputs matched to their screen setups, their groups put back (a player that kept running)
        _ = Liascape.Player.LiascapePlayerScreens.Sync();
        // the stopped wallpaper's session, on the player: Restore replays LastSession only when the player shows
        // nothing and no program runs
        if (legacyReaped > 0)
            _ = Task.Run(() =>
            {
                try { PlayerHelper.Restore(); }
                catch (Exception e) { Liascape.Player.LiascapePlayerClient.Log($"replaying the stopped session on liascape-player failed: {e.Message}"); }
            });
        var startup = SettingsService.Load();
        // auto-mute: the player's Signal when it can (liascape-player + its `automute` capability), else AudioMonitor here
        AudioMonitor.ReconcileEngine();
        app.Lifetime.ApplicationStopping.Register(() =>
        {
            var s = SettingsService.Load();
            // a running import goes on at the next start; before HandOff ends its ffmpeg, which it would take for its file's failure
            // Guard: scripts/test-folder-import.sh § cut off
            PendingImports.Stop();
            // the previews still to make go on in a detached worker (only started here, never waited for); every tool this
            // process runs ends (ChildProcess.StopAll)
            PreviewWorker.HandOff();
            AudioMonitor.Shutdown();
            FolderWatch.Stop(); // no pass starts while the app stops
            SteamClientHold.Shutdown(); // "Playing Wallpaper Engine" ends with the app, not after the linger
            SteamAnonymous.Shutdown(); // every Steam client session: an open one keeps the process alive (its thread)
        });

        // WE auto-import on startup, off-thread so the API is up immediately;
        // the UI refreshes its library on the library-synced WS event.
        _ = Task.Run(() =>
        {
            ItemFilesWatch.Follow();
            try { Program.RunHeadlessAutoSync(); EventBus.Broadcast("library-synced", new Events.LibrarySynced(0)); }
            catch { }
            PresetBases.Watch(); // from here every base that comes, goes or moves reaches a running rotation
            // every scene without an offline loudness estimate for its current configuration (new since the last run,
            // incomplete then, or a run cancelled / cut short by a restart) — one nice'd child at a time
            SceneLoudnessOps.AfterImport("startup");
            ScenePrewarmOps.Library("startup"); // the newest scenes, what the sync added among them
            LibraryFactsOps.Kick("startup"); // Steam tags, trailers and frame sizes the library doesn't have yet
            // a plan looks at the file again, and one still being written says so each time: never one plan right after the other
            FileStamp.Replaced += () => PreviewBackfill.KickAt(DateTime.UtcNow.AddSeconds(3), "a linked file was replaced");
            FileStamp.Replaced += LibraryService.KickLoudnessForFiles;
            PreviewBackfill.Kick("startup"); // every card's previews it doesn't have yet
            // whether a detached previews worker can get its own systemd scope, known before a stop needs it (PreviewWorker)
            UserScope.Warm(Console.WriteLine);
            FolderImportOps.CarryOn(); // the imports the last run didn't end
            FolderWatch.Start(); // the watched folders: what changed while the app was closed, then live
            // the autostart entry follows the setting and this install's command (an AppImage moved, a new install)
            try { Autostart.Sync(SettingsService.Load()); } catch (Exception e) { Console.WriteLine($"autostart: {e.Message}"); }
            // the tray icon (after UserScope.Warm: its own systemd scope is known by now); one already running reconnects
            // by itself when serve.port is written
            try { TrayHelper.Sync(SettingsService.Load()); } catch (Exception e) { Console.WriteLine($"tray: {e.Message}"); }
        });

        // the preview clips no card can ask for any more (sources gone or changed, replaced variants, unfinished encodes)
        // then the library's clips follow "Video preview quality" where a sweep was cut short by the last exit
        _ = Task.Run(() => { try { ClipStore.Sweep(); } catch (Exception e) { Console.WriteLine($"clips: sweep failed: {e.Message}"); } ClipStore.ResumeSweep(); });

        // While the app is open, measure any un-measured library audio in the background so loudness
        // normalization is ready before clips play (only when the feature is on).
        if (startup.NormalizeAudio)
            _ = Task.Run(async () => { try { await LibraryService.BackfillLoudnessAsync(); } catch { } });

        app.WaitForShutdown();
    }

    // Push live settings onto the (startup-built, reused) provider instances per request. Without this
    // the workshop/WE services keep their startup defaults (e.g. AllowScenes=false), so toggling scene
    // support has no effect and scene-only results (Puppet Warp etc.) are silently filtered to 0.
    // a request's `screen`: a screen's id, or "all" / absent
    private static string ApplyTarget(string? screen) => string.IsNullOrEmpty(screen) ? "all" : screen;

    // One Browse result into the library by its source's own download path: /download, and an import from a link once the
    // link names its source and item (Web/LinkImportOps.cs), so neither has a download of its own.
    internal static async Task<IResult> DownloadResultAsync(int source, WallpaperResult result, bool apply, string? screen, bool oneOff, CancellationToken ct)
    {
        if (BrowseSources.At(source) is not { } src) return Results.BadRequest("bad source");
        // a Workshop item the download mode can't fetch now (WorkshopDownloader.Blocked; a one-off's route): 400 {error}
        // before anything reaches Steam. A WE-local folder's item (a path, not a page) only imports from disk.
        // Guard: test-steam-signin.sh § 2 (one-off)
        if (!string.IsNullOrEmpty(result.WorkshopId) && result.PageUrl.StartsWith("http", StringComparison.Ordinal)
            && (oneOff ? WorkshopDownloader.OneOffRouteFor(SettingsService.Load()).Missing
                : WorkshopDownloader.Blocked(SettingsService.Load(), WorkshopDownloader.WorkshopAction.Download)) is { } refused)
            return Results.Json(new { error = refused }, statusCode: 400);
        async Task<LibraryItem> Get() => await AppOps.DownloadAsync(await src.GetDownloadDetailAsync(result), result.ThumbnailUrl, result.PageUrl, ct,
            result.AnimatedThumbnailUrl, oneOff, src.Library);
        LibraryItem item;
        try { item = src.Library is { } library ? await OnceAsync(library, result.PageUrl, Get, ct) : await Get(); }
        // Skip / Stop in the Steam to-do: not a failure — the card leaves its download with "Skipped" (.claude/rules/backend/sources-steam.md § Workshop downloads)
        catch (WorkshopDownloader.SkippedException e) { return Results.Json(new ImportedAnswer(Skipped: true, Message: e.Message)); }
        if (apply)
        {
            // a preset plays once its base scene is here: wait for the base fetch its download started (the base's own
            // mode and bounds; a cancelled request stops waiting, the fetch goes on). One that still can't play
            // downloaded fine: the item and the reason it isn't applied, never a "Download failed".
            // Guard: test-steam-signin.sh § 2 (presets) "download & apply"
            await PresetDownloads.BaseFetchOverAsync(item.VideoPath, result.PageUrl, ct);
            IResult NotApplied(string why)
            {
                var o = JsonSerializer.SerializeToNode(item, new JsonSerializerOptions(JsonSerializerDefaults.Web))!.AsObject();
                o[EventBus.Wire(nameof(ImportedAnswer.NotApplied))] = why;
                return Results.Json(o);
            }
            if (PlayerHelper.UnplayableReason(item.VideoPath) is string why) return NotApplied(why);
            // as /apply plays it, on the screen named when the download was asked for. Its refusal (scenes off or unplayable
            // here, no player binary; that screen unplugged, left unused or without scenes by now) is the same answer: nothing
            // plays, on no other screen either. Guard: probe-screens screens:apply:download, screens:apply:refused
            try { if (ScreenOps.ApplyOn(ApplyTarget(screen), item.VideoPath) is string refusedHere) return NotApplied(refusedHere); }
            catch (InvalidOperationException e) { return NotApplied(e.Message); }
        }
        return Results.Json(item);
    }

    // A website's wallpaper is in the library once: a page the library has an item from is answered with that item, the site not
    // asked, and one being downloaded already (a selection of cards with it among them, its link pasted meanwhile) is waited for,
    // then answered the same. The download waited for cancelled or failed: this one is the download. (A Workshop item's folder is
    // its id, so it can't double.) Guard: scripts/test-item-actions.sh § browse download "asked for …"
    private static readonly System.Collections.Concurrent.ConcurrentDictionary<string, Task> _coming = new(StringComparer.Ordinal);
    private static async Task<LibraryItem> OnceAsync(string library, string page, Func<Task<LibraryItem>> get, CancellationToken ct)
    {
        var mine = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
        while (!_coming.TryAdd(page, mine.Task))
            if (_coming.TryGetValue(page, out var other)) await other.WaitAsync(ct);
        try { return LibraryService.LoadFrom(library, page) ?? await get(); }
        finally { _coming.TryRemove(page, out _); mine.SetResult(); }
    }

    // GET /sources: every Browse source in its Sources section's order with its traits. Guard: scraper-selftest "sources: what /sources answers, …"
    internal static IEnumerable<SourceAnswer> SourcesAnswer(AppSettings s) =>
        BrowseSources.All.Select((p, i) => new SourceAnswer(i, p.Name, p.SupportsSearch, p.SupportsPagination, p.SupportsSorting,
            p.SupportsTagFilter, p.SupportsLocalFilter, p.SupportsPopular, p.PageSizeHint, p.AvailableWith(s), p.OnByDefault, p.ReadyWith(s)));
    // the camelCase names are the wire's: the self-tests serialize it with the default options too
    [ApiShape] public sealed record SourceAnswer(int index, string name, bool supportsSearch, bool supportsPagination, bool supportsSorting,
        bool supportsTagFilter, bool supportsLocalFilter, bool supportsPopular, int pageSizeHint, bool available, bool onByDefault, bool ready);

    // Cache an animated gif, trimming a leading fade-from-black (frame 0 black → loop flashes black).
    // Detect the leading black segment with ffmpeg blackdetect, trim from its end, re-encode (palette).
    // Falls back to the raw bytes on any failure (an ffmpeg out of its time too: the next ask would only take as long and end
    // the same) / no leading black. One-time per gif (then cached).
    // A trim cut off, by the stop or by a full disk, says nothing about the gif: it throws and leaves no file, so the next ask
    // makes it again.
    // Guard: scripts/test-card-pictures.sh "cut off", "a full disk".
    private const string DISK_FULL = "No space left on device"; // ffmpeg's words for it
    private static readonly Regex _blackRe = new(@"black_start:([\d.]+)\s+black_end:([\d.]+)", RegexOptions.Compiled);
    // `background`: the preview backfill's (PreviewBackfill.cs): nice'd ffmpeg outside the cards' gate
    private static async Task CacheGifTrimmed(byte[] data, string outPath, bool background = false)
    {
        // both temporaries carry outPath's name (Extracting); outPath itself appears only whole
        string src = outPath + ".src.gif", cut = outPath + ".cut.gif";
        try
        {
            await File.WriteAllBytesAsync(src, data);
            var done = src;
            try
            {
                double ss = FindLeadingBlack(src, background);
                if (ss > 0)
                {
                    var (exit, err) = RunFfmpeg(["-y", "-ss", ss.ToString(System.Globalization.CultureInfo.InvariantCulture), "-i", src,
                        "-vf", "split[s0][s1];[s0]palettegen[p];[s1][p]paletteuse", "-loop", "0", cut], background);
                    if (err.Contains(DISK_FULL, StringComparison.Ordinal)) throw new IOException($"the disk is full: {outPath}");
                    if (exit == 0 && ImageFile.Whole(cut)) done = cut;
                }
            }
            catch (Exception e) when (e is not (OperationCanceledException or IOException)) { }
            File.Move(done, outPath, true);
        }
        finally { foreach (var f in new[] { src, cut }) try { File.Delete(f); } catch { } }
    }

    // Where a gif's leading fade-from-black ends (s), or 0 without one. Shared with the gif previews played as videos
    // (ClipStore.cs), which cut the same lead so their loop has no black seam either. 0 on a failure too, and when the stop
    // cut the look short: no clip is made from that one, its encode never starts (ChildProcess.Start).
    internal static double LeadingBlack(string gif, bool background)
    {
        try { return FindLeadingBlack(gif, background); } catch { return 0; }
    }
    private static double FindLeadingBlack(string gif, bool background)
    {
        // blackdetect → stderr lines: "black_start:0 black_end:0.4 ..."
        var det = RunFfmpeg(["-hide_banner", "-i", gif, "-vf", "blackdetect=d=0.03:pix_th=0.10", "-an", "-f", "null", "-"], background);
        var m = _blackRe.Match(det.Err);
        return m.Success && double.TryParse(m.Groups[1].Value, System.Globalization.CultureInfo.InvariantCulture, out var bs)
            && bs < 0.15 && double.TryParse(m.Groups[2].Value, System.Globalization.CultureInfo.InvariantCulture, out var be) && be > 0.02 ? be : 0;
    }

    // A non-black/white STILL for the card thumbnail (so a card whose gif isn't playing doesn't show the gif's
    // black frame-0). First frame with YAVG 30–225, else frame 1, else frame 0.
    private static void ExtractStill(string gifPath, string outJpg, int width = 0, bool background = false)
    {
        string tmp = outJpg + ".tmp.jpg";
        // PERF: decode-to-size — downscale the still to the card's pixel width (never upscale: min(w,iw)).
        // Card thumbs are ~160–360px but previews are ~1024px → a big GPU texture per card = memory + GC.
        // The enlarged modal asks for the native still (width=0) so it stays crisp → no quality loss.
        // lanczos = sharp downscale; -q:v 2 = near-lossless JPEG (the default mjpeg qscale was ugly).
        string scale = width > 0 ? $",scale='min({width},iw)':-2:flags=lanczos" : "";
        string[] picks = ["signalstats,metadata=select:key=lavfi.signalstats.YAVG:value=30:function=greater,metadata=select:key=lavfi.signalstats.YAVG:value=225:function=less", "select=eq(n\\,1)", "select=eq(n\\,0)"];
        try
        {
            foreach (var pick in picks)
                try
                {
                    try { File.Delete(tmp); } catch { }
                    // a whole picture, whatever ffmpeg said of its source (a damaged gif still has good frames); a full disk
                    // cuts it off, and half of one would be this card's picture for good. So would the next pick's: a black
                    // frame is small enough to fit.
                    // Guard: scripts/test-card-pictures.sh "a full disk"
                    var (_, err) = RunFfmpeg(["-i", gifPath, "-vf", pick + scale, "-frames:v", "1", "-q:v", "2", tmp, "-y"], background);
                    if (err.Contains(DISK_FULL, StringComparison.Ordinal)) return;
                    if (ImageFile.Whole(tmp)) { File.Move(tmp, outJpg, true); return; }
                }
                catch { }
        }
        finally { try { File.Delete(tmp); } catch { } }
    }

    // PERF: cap concurrent ffmpeg. A fast scroll over hundreds of gif cards fires many /still + /anim
    // requests at once; ungated, each spawns up to 3 ffmpeg → CPU meltdown + slow thumbnails. Bound to
    // ~half the cores (min 2, max 6). Measured on 24 cores, 24 gif stills: 2 at once 456 ms, 4 250 ms, 6 183 ms, 8 135 ms,
    // 12 115 ms — past 6 a card waits a few ms less for twice the CPU the UI's frames share.
    // `background` (the preview backfill, one at a time already): under `nice -n 19 ionice -c3`, and outside the gate, so it
    // never takes a slot a card on screen waits for.
    private static readonly SemaphoreSlim _ffmpegGate = new(Math.Clamp(Environment.ProcessorCount / 2, 2, 6));
    private static (int Exit, string Err) RunFfmpeg(string[] args, bool background = false)
    {
        if (!background) _ffmpegGate.Wait();
        try
        {
            var run = ChildProcess.RunAsync(background ? "nice" : "ffmpeg",
                background ? ["-n", "19", "ionice", "-c3", "ffmpeg", .. args] : args, TimeSpan.FromSeconds(60)).GetAwaiter().GetResult();
            // a stop that signals the whole unit or session reaches ffmpeg before this process ends its tools: it finishes
            // the half it has and exits 255, which is the stop too, not its word on the file
            if (run.Exit == 255 && run.Err.Contains("received signal", StringComparison.Ordinal)) throw new OperationCanceledException("ffmpeg was stopped");
            // what a killed one wrote is half a picture: callers catch the throw and don't look at it
            return run.Exit is { } exit ? (exit, run.Err) : throw new InvalidOperationException("ffmpeg isn't installed, or ran out of time");
        }
        finally { if (!background) _ffmpegGate.Release(); }
    }

    // In-flight dedup: concurrent requests for the SAME output file share one extraction Task (instead
    // of N threads racing to write the same path + running N× the ffmpeg work). Keyed by output path.
    private static readonly System.Collections.Concurrent.ConcurrentDictionary<string, Task> _extracting = new();
    private static readonly object _logLock = new(); // serializes /debug/log appends
    private static Task ExtractOnce(string outPath, Func<Task> make) =>
        _extracting.GetOrAdd(outPath, key => Task.Run(async () =>
        {
            try { await make(); } finally { _extracting.TryRemove(key, out _); }
        }));
    // where /still and /anim keep what they made (Settings → Housekeeping's "thumbs", AppOps.CacheCategories)
    internal static string PreviewCacheDir => Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.UserProfile),
        ".cache", "liascape", "workshop_previews");
    // an extraction in flight owns `file`: its output, or a temporary named after it (`<out>.tmp.jpg`, `<out>.src.gif`, `<out>.cut.gif`, a
    // remote preview's `<hash>.<ext>` and `<hash>.<id>.part<ext>` under the key `<hash>`), so a cache clear leaves it to finish
    internal static bool Extracting(string file)
    {
        if (_extracting.Keys.Any(k => file.StartsWith(k, StringComparison.Ordinal))) return true;
        lock (_remote) return _remote.Keys.Any(k => file.StartsWith(k, StringComparison.Ordinal));
    }

    // ---- a remote preview (a Workshop card's gif on Steam's image CDN): ONE download, shared by its still and its gif ----
    // PERF: the page holds one of the media origin's 6 browser connections for every /still and /anim until its answer, and
    // the rest wait in line for one: the download from the CDN is what each one waits on. So a card's still and gif share a
    // single download (the still is made from the gif /anim keeps), and a download nobody waits for any longer (the page
    // dropped its list: Card.tsx aborts its loads) stops at once instead of taking the link from the next list's.
    // Guard: scripts/test-card-pictures.sh.
    private sealed class RemoteFetch
    {
        public readonly CancellationTokenSource Cts = new();
        public Task<string> Task = null!;
        // the preview's bytes as they came, before its trim: what /still makes its frame from. PERF: the trim (blackdetect over
        // every frame, then a palette re-encode when the gif opens on black: 0.2–3 s of ffmpeg a gif here) is only for the gif
        // /anim serves and only cuts black frames, which the still skips anyway, so a card's still waits for its download
        // alone and the trim runs beside it. Guard: scripts/test-card-pictures.sh "still before trim".
        public readonly TaskCompletionSource<(byte[] Bytes, string Ext)> Raw = new(TaskCreationOptions.RunContinuationsAsynchronously);
        public int Waiters;
    }
    private static readonly Dictionary<string, RemoteFetch> _remote = new();
    private static readonly string[] _previewExts = [".gif", ".webp", ".png", ".jpg"];
    private static string UrlHash(string u) =>
        Convert.ToHexString(System.Security.Cryptography.SHA256.HashData(System.Text.Encoding.UTF8.GetBytes(u)))[..24];

    // the remote preview `u`'s cached file, or null. A cached one needs no address check: nothing is fetched (and it still
    // shows offline)
    private static string? RemoteCached(string u)
    {
        var key = Path.Combine(PreviewCacheDir, UrlHash(u));
        return _previewExts.Select(e => key + e).FirstOrDefault(File.Exists);
    }

    // The remote preview `u` as a cached file: a gif trimmed of its fade from black, any other picture as it came. Downloads it
    // unless cached; a request already downloading it is joined. Throws when it can't be had, or when `aborted` fires.
    private static async Task<string> RemotePreview(string u, CancellationToken aborted)
    {
        Directory.CreateDirectory(PreviewCacheDir);
        if (RemoteCached(u) is { } cached) return cached;
        var key = Path.Combine(PreviewCacheDir, UrlHash(u));
        // a fetch that finished since the check above left its file and its entry is gone
        if (JoinFetch(u, key) is not { } f) return RemoteCached(u) ?? throw new FileNotFoundException(u);
        try { return await f.Task.WaitAsync(aborted); }
        finally { LeaveFetch(key, f); }
    }

    // What /still makes the remote preview `u`'s frame from: its cached file, else the download's bytes as soon as they are in
    // (before the trim /anim waits for). Joins the same one download as RemotePreview.
    private static async Task<(string? File, byte[]? Bytes, string Ext)> RemoteStillSource(string u, CancellationToken aborted)
    {
        Directory.CreateDirectory(PreviewCacheDir);
        if (RemoteCached(u) is { } cached) return (cached, null, Path.GetExtension(cached));
        var key = Path.Combine(PreviewCacheDir, UrlHash(u));
        if (JoinFetch(u, key) is not { } f)
            return RemoteCached(u) is { } done ? (done, null, Path.GetExtension(done)) : throw new FileNotFoundException(u);
        try { var (bytes, ext) = await f.Raw.Task.WaitAsync(aborted); return (null, bytes, ext); }
        finally { LeaveFetch(key, f); }
    }

    // joins the download of `u` under `key`, starting it when none runs; null when it finished meanwhile (its file is cached)
    private static RemoteFetch? JoinFetch(string u, string key)
    {
        lock (_remote)
        {
            if (!_remote.TryGetValue(key, out var f))
            {
                if (RemoteCached(u) != null) return null;
                var mine = f = new RemoteFetch();
                _remote[key] = f;
                f.Task = Task.Run(async () =>
                {
                    try { return await DownloadPreview(u, key, mine); }
                    catch (Exception e) { mine.Raw.TrySetException(e); throw; }
                    finally { lock (_remote) if (_remote.TryGetValue(key, out var cur) && cur == mine) _remote.Remove(key); }
                });
            }
            f.Waiters++;
            return f;
        }
    }

    private static void LeaveFetch(string key, RemoteFetch f)
    {
        lock (_remote)
        {
            // the last one waiting left before the download was in: stop it, and let the next ask start afresh. A download
            // that is in finishes its trim (local work, and /anim's file) whoever still waits.
            if (--f.Waiters == 0 && !f.Raw.Task.IsCompleted)
            {
                if (_remote.TryGetValue(key, out var cur) && cur == f) _remote.Remove(key);
                f.Cts.Cancel();
            }
        }
    }

    // a download made under its own temporary name, moved into place once whole: a stopped one leaves no file to serve, and
    // two of the same preview (one stopped, its follower) never write the same file at once
    private static async Task<string> DownloadPreview(string u, string key, RemoteFetch f)
    {
        var ct = f.Cts.Token;
        // the client's own timeout ends with the headers: the body gets the same 30 s, so a server that stalls mid-body
        // never holds the cards waiting for it
        using var deadline = CancellationTokenSource.CreateLinkedTokenSource(ct);
        deadline.CancelAfter(TimeSpan.FromSeconds(30));
        async Task<(byte[] Bytes, string Ext)> Fetch()
        {
            using var msg = new HttpRequestMessage(HttpMethod.Get, u);
            msg.Headers.TryAddWithoutValidation("User-Agent", FirefoxUA);
            using var resp = await Http.SendAsync(msg, HttpCompletionOption.ResponseHeadersRead, deadline.Token);
            resp.EnsureSuccessStatusCode();
            var mt = resp.Content.Headers.ContentType?.MediaType ?? "image/gif";
            return (await resp.Content.ReadAsByteArrayAsync(deadline.Token),
                mt.Contains("webp") ? ".webp" : mt.Contains("png") ? ".png" : mt.Contains("jpeg") ? ".jpg" : ".gif");
        }
        byte[] bytes; string ext;
        try { (bytes, ext) = await Fetch(); }
        // a broken connection (no status) or a server's own error says nothing about the picture, and a card whose picture
        // failed stays empty until it comes back into view (pictureRetry.ts): once more, in the same 30 s.
        // Guard: scripts/test-card-pictures.sh "hiccup"
        catch (Exception e) when (e is IOException or HttpRequestException { StatusCode: null or >= HttpStatusCode.InternalServerError })
        {
            await Task.Delay(1000, deadline.Token);
            (bytes, ext) = await Fetch();
        }
        // an error page answered with 200 isn't the preview: kept, it would be this card's picture for good.
        // Guard: scripts/test-card-pictures.sh "not a picture"
        if (!ImageFile.IsPicture(bytes)) throw new InvalidDataException("the answer is no picture");
        f.Raw.TrySetResult((bytes, ext)); // the still's frames, before the trim below
        var part = $"{key}.{Guid.NewGuid():N}.part{ext}";
        try
        {
            if (ext == ".gif") await CacheGifTrimmed(bytes, part); // strip leading fade-from-black
            else await File.WriteAllBytesAsync(part, bytes, ct);
            File.Move(part, key + ext, true);
        }
        finally { try { File.Delete(part); } catch { } }
        PruneAnimCache(Path.GetDirectoryName(key)!, PREVIEW_CACHE_CAP); // ~1 GB LRU cap (an updated preview = a new immutable URL → new file)
        return key + ext;
    }

    // how many /still and /anim requests wait for their file now: a card on screen. The preview backfill starts nothing
    // while one does (ClipStore's worker), so the cards scrolled into view go first.
    private static int _cardWaits;
    internal static int CardWaits => Volatile.Read(ref _cardWaits);
    private static async Task CardWait(Task t)
    {
        Interlocked.Increment(ref _cardWaits);
        try { await t; } finally { Interlocked.Decrement(ref _cardWaits); }
    }

    // ---- a library file's card still and trimmed gif: the names /still and /anim keep them under, and making them ----
    // Shared by the endpoints (a card asking) and the preview backfill (PreviewBackfill.cs, every library item ahead of its
    // card), so both find the same file. Keyed on path + write time (FileStamp): a replaced file makes a new one.
    internal const long PREVIEW_CACHE_CAP = 1024L * 1024 * 1024; // the LRU cap of PreviewCacheDir (PruneAnimCache)
    private static string LocalHash(string u)
    {
        string key = u; try { key = u + "|" + FileStamp.WriteTime(u).Ticks; } catch { }
        return Convert.ToHexString(System.Security.Cryptography.SHA256.HashData(System.Text.Encoding.UTF8.GetBytes(key)))[..24];
    }
    // decode-to-size: bucketed to 64 px so a handful of cache entries cover all card sizes; 0 = native
    internal static int StillWidth(int? w) => w is > 0 ? Math.Min(2048, ((w.Value + 63) / 64) * 64) : 0;
    internal static string LocalStillFile(string u, int width) => Path.Combine(PreviewCacheDir, LocalHash(u) + (width > 0 ? $"_still{width}.jpg" : "_still.jpg"));
    internal static string LocalTrimFile(string gif) => Path.Combine(PreviewCacheDir, LocalHash(gif) + "_trim.gif");
    internal static Task MakeLocalStill(string u, int width, bool background = false)
    {
        var jpg = LocalStillFile(u, width);
        Directory.CreateDirectory(PreviewCacheDir);
        return File.Exists(jpg) ? Task.CompletedTask : ExtractOnce(jpg, () =>
        {
            if (File.Exists(jpg)) return Task.CompletedTask; // won the race already
            ExtractStill(u, jpg, width, background); // ffmpeg reads the local file directly
            PruneAnimCache(PreviewCacheDir, PREVIEW_CACHE_CAP);
            return Task.CompletedTask;
        });
    }
    internal static Task MakeLocalTrim(string gif, bool background = false)
    {
        var trimmed = LocalTrimFile(gif);
        Directory.CreateDirectory(PreviewCacheDir);
        return File.Exists(trimmed) ? Task.CompletedTask : ExtractOnce(trimmed, async () =>
        {
            if (File.Exists(trimmed)) return;
            await CacheGifTrimmed(await File.ReadAllBytesAsync(gif), trimmed, background); // strip leading fade-from-black
            PruneAnimCache(PreviewCacheDir, PREVIEW_CACHE_CAP);
        });
    }

    // LRU-bound the animated-preview cache by total SIZE (gifs vary 0.3–1MB+, so size is more
    // predictable than a file count). Keep the most-recently-used up to maxBytes; delete the rest.
    private static void PruneAnimCache(string dir, long maxBytes)
    {
        try
        {
            var files = new DirectoryInfo(dir).GetFiles().OrderByDescending(f => f.LastAccessTimeUtc).ToArray();
            long total = 0;
            foreach (var f in files)
            {
                total += f.Length;
                if (total > maxBytes) try { f.Delete(); } catch { }
            }
        }
        catch { }
    }

    private static void MapEndpoints(WebApplication app)
    {
        app.MapGet("/health", () => Results.Ok(new { ok = true }));

        // ---- sources / browse / detail ----------------------------------------------------
        app.MapGet("/sources", () => Results.Json(SourcesAnswer(SettingsService.Load())));

        app.MapPost("/browse", async (BrowseReq r, HttpContext ctx) =>
        {
            if (BrowseSources.At(r.Source) is not { } p) return Results.BadRequest("bad source");
            try { return Results.Json(await BrowseOps.PageAsync(p, new SourceAsk(SettingsService.Load(), r.Filter, r.List, Sort: r.Sort), r.Page, r.Query, ctx.RequestAborted)); }
            // Steam asked us to slow down (SteamGate): say when to retry — nothing more was sent
            catch (SteamCooldownException e) { return Results.Json(e.Body, statusCode: 429); }
        });

        // every ticked source's page in one streamed answer (Browse's merged grid)
        app.MapPost("/browse/many", (HttpContext ctx, BrowseOps.ManyReq r) => BrowseOps.ManyAsync(ctx, r));

        app.MapPost("/detail", async (DetailReq r) =>
        {
            if (BrowseSources.At(r.Source) is not { } p) return Results.BadRequest("bad source");
            p.Configure(new SourceAsk(SettingsService.Load(), Browse: false));
            return Results.Json(await p.GetDetailAsync(r.Result));
        });

        // ---- settings / themes ------------------------------------------------------------
        // the Steam sign-in's secrets never leave the backend (the UI needs none of them: /steam/status says what it shows)
        app.MapGet("/settings", () => Results.Json(SettingsService.Load()));

        // DIAGNOSTIC: the renderer posts a heartbeat (+ long-task events) here; appended to a capped log
        // in a SEPARATE process so it survives a renderer main-thread wedge. When the UI freezes the
        // heartbeat stops — the gap timestamps the wedge and the last line before it = the trigger context
        // (tab, scrolling, gif/anim count, JS heap, fps). Read ~/.cache/liascape/freeze.log after a freeze.
        app.MapPost("/debug/log", async (HttpContext ctx) =>
        {
            string body;
            using (var sr = new StreamReader(ctx.Request.Body)) body = await sr.ReadToEndAsync();
            if (!string.IsNullOrWhiteSpace(body))
                try
                {
                    var path = Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.UserProfile),
                        ".cache", "liascape", "freeze.log");
                    lock (_logLock)
                    {
                        Directory.CreateDirectory(Path.GetDirectoryName(path)!);
                        if (File.Exists(path) && new FileInfo(path).Length > 5_000_000) File.Move(path, path + ".1", true);
                        File.AppendAllText(path, $"{DateTime.Now:HH:mm:ss.fff} {body.Trim()}\n");
                    }
                }
                catch { }
            return Results.Ok();
        });
        // the caches Settings → Housekeeping can clear (AppOps.CacheCategories): each one's size, and a clear of the ones named
        // ({ids: [...]} → what each freed and still holds; an unknown or no id → 400, nothing deleted).
        app.MapGet("/cache/size", () =>
        {
            return Results.Json(new CacheSizesAnswer(AppOps.CacheCategories.Select(AppOps.SizeOf).ToList()));
        });
        app.MapPost("/cache/clear", (CacheClearReq? r) =>
        {
            var ids = r?.Ids ?? [];
            if (ids.Count == 0) return Results.Json(new { error = "ids: name at least one cache" }, statusCode: 400);
            var unknown = ids.Where(id => AppOps.CacheCategoryOf(id) == null).ToList();
            if (unknown.Count > 0) return Results.Json(new { error = $"unknown cache: {string.Join(", ", unknown)}" }, statusCode: 400);
            var done = AppOps.ClearCaches(ids.Distinct().Select(id => AppOps.CacheCategoryOf(id)!));
            if (ids.Any(id => id is "thumbs" or "clips")) PreviewBackfill.KickAfterSettings("the previews were cleared");
            return Results.Json(new CacheClearedAnswer(done, done.Sum(c => c.FreedBytes), done.Sum(c => c.Count)));
        });
        // PATCH semantics: the body's keys over the saved settings, the rest kept (SettingsService.Patch —
        // the UI posts its whole copy, a script or agent may post just {"Volume": 50}); a bad value → 400.
        app.MapPost("/settings", (JsonElement body, HttpRequest req) =>
        {
            // phase timing: logged when the whole handler is slow (or always with LIASCAPE_PROFILE_SETTINGS=1)
            var psw = System.Diagnostics.Stopwatch.StartNew();
            var phases = new List<string>();
            long lastMs = 0;
            void Mark(string what) { long now = psw.ElapsedMilliseconds; phases.Add($"{what} {now - lastMs}"); lastMs = now; }
            AppSettings prev, s;
            try { (prev, s) = SettingsService.Patch(body); }   // keeps LastSession + the Steam sign-in from disk
            catch (JsonException e) { return Results.BadRequest(new { error = e.Message }); }
            Mark("load+save");
            // ONE resolver pass for all of it — every live source its own effective volume/speed (override ?? new global,
            // so a global change never clobbers an item's own), af, mute and decode settings + the layer fit, diffed
            // against what it runs (player-adapter.md § Targeting)
            PlayerHelper.ApplyEffectiveLive();
            Mark("resolve");
            // "Scene frame rate": every screen without its own, live (`out:<c>.scene_fps`)
            if (prev.SceneFps != s.SceneFps) Liascape.Player.LiascapePlayerMedia.QueueSceneFps();
            // the scene GPU budget / VRAM guard / low-VRAM mode: player-level props, live (diffed)
            Liascape.Player.LiascapePlayerMedia.ApplyGpuSettings(prev, s);
            // pause when covered: a player-level prop, live (diffed)
            Liascape.Player.LiascapePlayerMedia.ApplyCoverSetting(prev, s);
            // when normalization is on, (re)start the background measurement backfill so all clips get measured
            // while open — off this thread (it was 0.15–0.5 s of every no-op save: the whole library scan ran here)
            if (s.NormalizeAudio) LibraryService.KickLoudnessBackfill(force: !prev.NormalizeAudio);
            // "Play scenes" turned on: the scenes in the watched folders come in now
            if (s.AllowScenes && !prev.AllowScenes) FolderWatch.KickAll();
            Mark("backfill");
            // Browse's sources follow Settings' switches in every open page (the saving page's id: it skips its own echo, which
            // could land after a newer flip of its own). Guard: probe-settings sources:live
            if (!prev.SourcesOn.OrderBy((kv) => kv.Key, StringComparer.Ordinal).SequenceEqual(s.SourcesOn.OrderBy((kv) => kv.Key, StringComparer.Ordinal)))
                EventBus.Broadcast("settings-changed", new Events.SettingsChangedSources(s.SourcesOn, ClientOf(req)));
            // the library's preview clips follow the quality, up and down, once the choice settles (off this thread)
            if (prev.VideoPreviewQuality != s.VideoPreviewQuality) ClipStore.QualityChanged(s.VideoPreviewQuality);
            // what every card shows changed: the previews made ahead of the cards follow it (planned off this thread)
            if (prev.VideoPreviewQuality != s.VideoPreviewQuality || !prev.PreviewOnHover.SequenceEqual(s.PreviewOnHover)
                || !prev.PreviewNotHovered.SequenceEqual(s.PreviewNotHovered) || prev.GifPreviewsAsVideo != s.GifPreviewsAsVideo)
                PreviewBackfill.Kick("settings");
            // the rotation, the start mode, the transition and "when no monitor shows the wallpaper" → every running
            // playlist that follows them, a screen's own too
            AppOps.ApplySettingsToRotations(prev, s);
            // React live only when an AutoMute field changed — Start (restarts) when enabled,
            // Stop (also unmutes) when disabled. Applies to the currently-playing wallpaper immediately.
            bool amChanged = prev.AutoMute != s.AutoMute
                || prev.AutoMuteDelayMs != s.AutoMuteDelayMs
                || prev.AutoUnmuteDelayMs != s.AutoUnmuteDelayMs
                || prev.AutoMuteMinLevelDb != s.AutoMuteMinLevelDb
                || prev.AutoMuteOnlyIfMprisActive != s.AutoMuteOnlyIfMprisActive;
            if (amChanged) AudioMonitor.ReconcileEngine(settingChanged: true);
            // "Start with your desktop": the autostart entry is written or removed now
            if (prev.StartWithDesktop != s.StartWithDesktop) Autostart.Sync(s);
            // "Show a tray icon": the helper starts or stops now
            if (prev.ShowTrayIcon != s.ShowTrayIcon) TrayHelper.Sync(s);
            // the tray's Volume shows what the volume keys move: re-read by the tray on this event (pages keep their own
            // settings and hear nothing: a settings-changed would echo a dragged slider back to it). Guard: scripts/test-tray.sh § volume
            if (prev.Volume != s.Volume || prev.VolumeKeyTarget != s.VolumeKeyTarget) EventBus.Broadcast("tray-changed", new { });
            Mark("rest");
            if (psw.ElapsedMilliseconds > 100 || Environment.GetEnvironmentVariable("LIASCAPE_PROFILE_SETTINGS") == "1")
                Console.WriteLine($"/settings: {psw.ElapsedMilliseconds} ms ({string.Join(", ", phases)})");
            return Results.Ok();
        });
        app.MapGet("/themes", () => Results.Json(ThemeService.All));
        // whether liascape-player can run (+ why not), what runs, scene and low-VRAM status (Settings reads it)
        app.MapGet("/player-engine", () => Results.Json(Liascape.Player.PlayerStatus.Status()));
        // API: which features can't work here because a build piece / runtime tool is missing (FeatureHealth) — the
        // Settings page's warning icons (one quick player hello; CLI checks cached 30 s).
        app.MapGet("/health/features", () => Results.Json(new FeaturesAnswer(FeatureHealth.Report(SettingsService.Load()))));
        // API: "Start with your desktop" — whether this session runs autostart entries, the line for the compositor's config
        // when it doesn't, and the entry as it is after making it match the setting (Autostart.Sync)
        app.MapGet("/autostart", () => Results.Json(Autostart.Sync(SettingsService.Load())));
        app.MapPost("/library/import", async (ImportReq r) =>
        {
            var item = await ImportService.ImportAsync(r.Path, r.Title);
            SceneLoudnessOps.Imported(item, "import");
            if (item != null) { LibraryFactsOps.Kick("import"); PreviewBackfill.Kick("import"); } // its frame size; its card's previews
            return item != null ? Results.Json(item) : Results.BadRequest(new { error = File.Exists(r.Path)
                ? "It was removed from the library while it was being added" : "The file isn't there any more" });
        });

        // a folder's (or a dropped file's) wallpapers, listed before anything lands; then the ticked ones imported in the
        // background, the folder watched from then on if asked (Web/FolderImportOps.cs, Web/FolderWatch.cs)
        app.MapPost("/library/scan", async (FolderImportOps.ScanReq r) => r.Paths is { Count: > 0 } p
            ? Results.Json(await Task.Run(() => FolderImportOps.Scan(p))) : Results.BadRequest(new { error = "paths: name a folder or a file" }));
        app.MapPost("/library/import-found", (FolderImportOps.ImportFoundReq r) => Results.Json(FolderImportOps.ImportFound(r)));
        // the imports that didn't end in the library, until a page has shown them (Web/ImportFailures.cs)
        app.MapGet("/library/import-failures", () => Results.Json(ImportFailures.Untold()));
        app.MapPost("/library/import-failures/seen", (ImportFailures.SeenReq r) => { ImportFailures.Seen(r.Paths ?? []); return Results.Json(ImportFailures.Untold()); });
        app.MapPost("/library/watched", (FolderImportOps.WatchedReq r) => FolderImportOps.EditWatched(r) is { } ok
            ? Results.Json(ok) : Results.BadRequest(new { error = "path: an absolute path to a folder" }));

        // ---- library ----------------------------------------------------------------------
        // a slow answer logs its steps (LibraryTiming), one whose page gave up waiting too
        app.MapGet("/library", async (HttpContext ctx) =>
        {
            var timing = new LibraryTiming();
            var items = WorkshopSubOps.MarkSubscribed(LibraryService.LoadAll(timing), timing);
            ItemFilesWatch.Served(items);
            try { await Results.Json(items).ExecuteAsync(ctx); }
            finally { timing.Done(); }
        });
        app.MapPost("/library/delete", (LibraryItem item, HttpRequest req) =>
        {
            // off the playlist bars and the screen too, every page told, as a trash. Guard: scripts/test-item-actions.sh § the bar
            var failed = new List<LibraryItem>();
            AppOps.Trash([item], undoable: false, failed: failed, client: ClientOf(req));
            return failed.Count == 0 ? Results.Ok() : Results.Json(new { error = $"Couldn't delete {item.Title}" }, statusCode: 500);
        });
        app.MapPost("/library/clear", () => { AppOps.ClearLibrary(); return Results.Ok(); });
        // save the override (drops to global when == global) THEN apply it live to the playing wallpaper
        // 409: the item's library index can't be read or written, nothing saved (LibraryStore.SetMeta). Guard: scripts/test-library-facts.sh § 10
        static IResult ApplyOverride(string path, HttpRequest req) { PlayerHelper.ApplyOverrideLive(path); AppOps.BroadcastValues(path, ClientOf(req)); return Results.Ok(); }
        static IResult IndexUnreadable(string path) => Results.Json(new { error =
            $"Not saved: the library's index file for this item ({LibraryStore.Locate(path)?.Source}/index.json) can't be read or written" }, statusCode: 409);
        // `place` ("all", the screens following All, or a screen's id): what it has there alone, on a wallpaper set per screen;
        // 409 on one that isn't, 404 no such screen. Absent = on every screen, whichever it is.
        static IResult? NotThere(string path, string? place) => LibraryService.PlaceRefusal(path, place) is not { } why ? null
            : Results.Json(new { error = why }, statusCode: why == ScreenOps.NoSuchScreen ? 404 : 409);
        app.MapPost("/library/volume", (OverrideReq r, HttpRequest req) => NotThere(r.Path, r.Place) ?? (LibraryService.SaveVolumeOverride(r.Path, r.IntValue, r.Place)
            ? ApplyOverride(r.Path, req) : IndexUnreadable(r.Path)));
        app.MapPost("/library/speed", (OverrideReq r, HttpRequest req) => NotThere(r.Path, r.Place) ?? (LibraryService.SaveSpeedOverride(r.Path, r.DoubleValue, r.Place)
            ? ApplyOverride(r.Path, req) : IndexUnreadable(r.Path)));
        // the sidebar's "Same everywhere" / "Set per screen" (AppOps.SetPerScreen)
        app.MapPost("/library/per-screen", (PerScreenReq r) => AppOps.SetPerScreen(r.Path, r.On) is { } now ? Results.Json(now) : IndexUnreadable(r.Path));
        // Live PREVIEW during a slider drag: the volume|speed NOW — no persist. Cheap vs hammering /library/volume per
        // tick (an index.json write each, ×~60/s → a backlog the desktop only catches up with on release). The UI
        // throttles these, then persists once on release via /library/{volume,speed}.
        app.MapPost("/preview", (PreviewReq r) =>
        {
            // the Settings page's global Volume/Speed drag: every live wallpaper that follows the global
            // (no override of its own for that field — override ?? global); never an overridden one
            if (r.Global == true) { PlayerHelper.PreviewGlobal(r.Volume, r.Speed); return Results.Ok(); }
            // a screen's own Volume/Speed drag: that screen's sources (an item with its own value keeps it)
            if (!string.IsNullOrEmpty(r.Screen)) { Liascape.Player.LiascapePlayerMedia.PreviewScreen(r.Screen, r.Volume, r.Speed); return Results.Ok(); }
            // a per-item value → the EDITED item's source(s), not srcs:* — mid-transition `cur:*` is the incoming side,
            // so "what's playing" would move the other wallpaper.
            Liascape.Player.LiascapePlayerMedia.Preview(r.Volume, r.Speed, r.Paths, r.Place);
            return Results.Ok();
        });
        app.MapPost("/library/whitelist", (WhitelistReq r) =>
        {
            if (!LibraryService.SetWhitelisted(r.Path, r.Value)) return IndexUnreadable(r.Path);
            Liascape.Player.LiascapePlayerProgram.PushItem(r.Path); // a rotation's skip flag follows
            return Results.Ok();
        });
        // the sidebar's "Clear" on a crashed scene's chip → playable again (AppOps.ClearCrash). Guard: scripts/test-item-actions.sh § crash
        app.MapPost("/library/clear-crash", (PathReq r) => Results.Json(new CrashClearedAnswer(AppOps.ClearCrash(r.Path))));
        // Settings → Housekeeping's "Clear crash marks": every mark at once (AppOps.ClearAllCrashes). Guard: scripts/test-item-actions.sh § crash
        app.MapPost("/library/clear-crash-all", () => Results.Json(new CrashesClearedAnswer(AppOps.ClearAllCrashes())));
        // the sidebar's Redownload of a Workshop item Steam left unfinished (Web/RedownloadOps.cs): {done, openedInSteam, message};
        // 400 {error} = refused before anything reached Steam, 409 {error} = a step failed after. Guard: test-item-actions.sh § incomplete
        app.MapPost("/library/redownload", async (PathReq r, HttpContext ctx) =>
        {
            try { return Results.Json(await RedownloadOps.RedownloadAsync(r.Path, ctx.RequestAborted)); }
            catch (RedownloadOps.Refused e) { return Results.Json(new { error = e.Message }, statusCode: 400); }
            catch (Exception e) when (e is InvalidOperationException or TimeoutException) { return Results.Json(new { error = e.Message }, statusCode: 409); }
        });
        // a preset asked to play while its plain download ran: answers once its base's fetch is over (at once when none runs)
        // with whether the preset is still in the library and why it can't play, if it can't; nothing is played here. `Page`:
        // its download card. 503 = the app stops. Guard: test-presets.sh § 1 asked to play
        app.MapPost("/library/preset-base", async (PresetBaseReq r, HttpContext ctx) =>
        {
            using var over = CancellationTokenSource.CreateLinkedTokenSource(ctx.RequestAborted, app.Lifetime.ApplicationStopping);
            try { await PresetDownloads.BaseFetchOverAsync(r.Path, r.Page, over.Token); }
            catch (OperationCanceledException) { return Results.StatusCode(503); }
            bool there = LibraryStore.Locate(r.Path) != null && Path.Exists(r.Path);
            return Results.Json(new PresetBaseAnswer(there, there ? Presets.StatusOf(r.Path).Reason : null));
        });
        // a scene's user properties (project.json general.properties): the editor's list, a set / reset (saved per
        // item in its index, then live on its source(s) under liascape-player), and the drag twin (live, nothing saved)
        app.MapGet("/library/scene-props", (string path, string? place) => NotThere(path, place) ?? Results.Json(AppOps.SceneProps(path, place)));
        app.MapPost("/library/scene-props", (ScenePropReq r, HttpRequest req) => NotThere(r.Path, r.Place) ?? (AppOps.SetSceneProp(r, ClientOf(req)) is string err
            ? Results.BadRequest(new { error = err }) : Results.Json(AppOps.SceneProps(r.Path, r.Place))));
        app.MapPost("/library/scene-props/preview", (ScenePropReq r) => AppOps.PreviewSceneProp(r) is string err
            ? Results.BadRequest(new { error = err }) : Results.Ok());
        app.MapPost("/library/sync", () =>
        {
            var s = SettingsService.Load();
            ItemFilesWatch.Follow();
            var added = LibraryService.SyncWallpaperEngine(s.WorkshopFolder, s.AllowScenes, s.CopyFilesInsteadOfSymlinking);
            EventBus.Broadcast("library-synced", new Events.LibrarySynced(added.Count));
            SceneLoudnessOps.AfterImport("sync"); // new scenes + any whose folder was incomplete last time
            ScenePrewarmOps.Paths(added, "sync");
            LibraryFactsOps.Kick("sync");
            PreviewBackfill.Kick("sync");
            return Results.Json(new SyncedAnswer(added));
        });
        // a scene's offline loudness estimate (Settings → Sound → "Pre-measure scenes"; .claude/rules/backend/api.md § Scene loudness queue):
        // queue {paths?: [...] (none = every scene), force?: recalculate what's already estimated} → {queued}
        app.MapPost("/library/scene-loudness/estimate", (SceneLoudnessReq? r) =>
            Results.Json(new QueuedAnswer(SceneLoudnessOps.Enqueue(r?.Paths is { Count: > 0 } p ? p : null, r?.Force == true, "request"))));
        app.MapPost("/library/scene-loudness/cancel", () => Results.Json(new CancelledAnswer(SceneLoudnessOps.Cancel())));
        app.MapGet("/library/scene-loudness/status", () => Results.Json(SceneLoudnessOps.Status()));

        // ---- trash / undo (soft delete) ---------------------------------------------------
        // → {batch, failed: [{videoPath, title}], undo}. `failed`: an item whose saved entry in the trash couldn't be written or
        // whose folder couldn't be moved there (a full disk, a read-only folder) stays in the library with its files.
        // Guard: scripts/test-item-actions.sh § trash fails.
        // `undo`: the Undo stack as this trash left it, so the page offers Undo from this answer, however long its library read
        // takes. Guard: probe-hidden undo:heldReads
        app.MapPost("/library/trash", (TrashReq r, HttpRequest req) =>
        {
            var failed = new List<LibraryItem>();
            var batch = AppOps.Trash(r.Items, failed: failed, client: ClientOf(req));
            return Results.Json(new TrashAnswer(batch, NotRemoved(failed), AppOps.UndoDepth()));
        });
        app.MapPost("/library/undo", (HttpRequest req) => { var u = AppOps.Undo(ClientOf(req)); return Results.Json(new UndoAnswer(u.Ok, u.Count, u.Title, u.Message, u.Kind, u.Paths ?? [], (u.Failed ?? []).Select(f => new NotRestoredAnswer(f.Item.VideoPath, f.Item.Title, f.NameTaken)).ToList(), AppOps.UndoDepth())); });
        // the deleted wallpapers and saved playlists on disk, newest first, and the picked ones back (Helpers/LibraryTrash.cs,
        // Helpers/TrashedPlaylists.cs, AppOps.RestoreTrashed). A wallpaper is named by its batch, source and folder, a playlist by its
        // batch, never by a path; a request with one that names anything else → 400, nothing restored.
        // Guard: scripts/test-trash-view.sh, scripts/test-saved-playlists.sh § trash
        // A trash that can't be read is a 500, never an empty one: the page would say nothing is deleted.
        app.MapGet("/library/trash", () =>
        {
            try { return Results.Json(LibraryTrash.All()); }
            catch (Exception e) when (e is IOException or UnauthorizedAccessException)
            {
                Console.Error.WriteLine($"library: the trash can't be read: {e.Message}");
                return Results.Json(new { error = "what you deleted can't be read" }, statusCode: 500);
            }
        });
        app.MapPost("/library/trash/restore", (TrashRestoreReq r, HttpRequest req) =>
        {
            List<LibraryTrash.Id> ids = r.Items ?? [];
            List<string> playlists = r.Playlists ?? [];
            return ids.Count + playlists.Count > 0 && ids.All(LibraryTrash.Valid) && playlists.All(TrashedPlaylists.Valid)
                ? Results.Json(AppOps.RestoreTrashed(ids, playlists, ClientOf(req)))
                : Results.BadRequest(new { error = "items: name deleted wallpapers by batch, source and key; playlists: deleted playlists by batch" });
        });
        // ---- hidden cards (a card's right-click → Hide; the Hidden filter row's Unhide): Helpers/HiddenItems.cs ----------
        // GET → {library, browse}; POST {scope, hide: [{key, title, source?, card?}], unhide: [key]} → the new state
        // (broadcast as `hidden-changed`) and `undo`, the Undo stack after it. A Hide goes on that stack like a removal;
        // nothing touches a file.
        // A file that can't be read is a 500, never "nothing hidden": the Library would show what the user hid.
        // Guard: scripts/test-hidden.sh § torn
        app.MapGet("/hidden", () =>
        {
            try { return Results.Json(HiddenItems.Saved()); }
            catch (Exception e)
            {
                Console.Error.WriteLine($"hidden: {HiddenItems.FilePath} unreadable ({e.Message})");
                return Results.Json(HiddenUnread("the list of hidden wallpapers can't be read", HiddenItems.IsDamaged(e)), statusCode: 500);
            }
        });
        // the user's "Start over" on a damaged list → the state now and the name the old file is kept under (null: it could be
        // read again, so it stayed). Refused with the reason when it can't be read for another reason or can't be moved.
        // Guard: scripts/test-hidden.sh § start over
        app.MapPost("/hidden/start-over", () =>
        {
            try
            {
                var s = AppOps.StartHiddenOver(out var aside);
                return Results.Json(new HiddenStartedOverAnswer(s.Library, s.Browse, Path.GetFileName(aside), AppOps.UndoDepth()));
            }
            catch (Exception e)
            {
                Console.Error.WriteLine($"hidden: {HiddenItems.FilePath} not set aside ({e.Message})");
                return Results.Json(HiddenUnread($"the old list was left as it is ({e.Message.TrimEnd('.')})", HiddenItems.Damaged()), statusCode: 409);
            }
        });
        app.MapPost("/hidden", (HiddenReq r) =>
        {
            if (!HiddenItems.ValidScope(r.Scope)) return Results.BadRequest(new { error = "scope must be library or browse" });
            var hide = r.Hide ?? [];
            var why = HiddenItems.Refusal(hide.Select(h => h.Key).Concat(r.Unhide ?? []), hide.Select(h => h.Card));
            if (why != null) return Results.BadRequest(new { error = why });
            var s = (HiddenItems.State?)null;
            if (hide.Count > 0)
            {
                var entries = new Dictionary<string, HiddenItems.Entry>();
                foreach (var h in hide)
                    entries.TryAdd(h.Key!, new HiddenItems.Entry { Title = h.Title, Source = h.Source, Card = h.Card, HiddenAt = DateTime.UtcNow });
                s = AppOps.Hide(r.Scope!, entries);
            }
            if (r.Unhide is { Count: > 0 } un) s = AppOps.Unhide(r.Scope!, un);
            s ??= HiddenItems.Saved(); // unreadable: a 500, as the page would take an empty answer for nothing hidden
            return Results.Json(new HiddenAnswer(s.Library, s.Browse, AppOps.UndoDepth()));
        });
        app.MapGet("/library/undo-depth", () => Results.Json(AppOps.UndoDepth()));
        app.MapGet("/library/duration", async (string path, HttpContext ctx) => ApiSecurity.MediaAllowed(path)
            ? Results.Json(new DurationAnswer(await AppOps.GetDurationSecondsAsync(path, ctx.RequestAborted))) : Results.Json(new { error = "not a library path" }, statusCode: 403));

        // ---- download (web sources) --------------------------------------------------------
        app.MapPost("/download", (DownloadReq r, HttpContext ctx) => DownloadResultAsync(r.Source, r.Result, r.Apply, r.Screen, r.OneOff, ctx.RequestAborted));
        // an import from a link (Import → "Import from a link…", a link pasted on the Library): what it names, then that item
        // downloaded by its own source's path (Web/LinkImportOps.cs). Guard: scripts/test-item-actions.sh § link
        app.MapPost("/library/link", async (LinkReq r, HttpContext ctx) => await LinkImportOps.ResolveAsync(r.Url, ctx.RequestAborted));
        app.MapPost("/library/import-link", async (LinkReq r, HttpContext ctx) => await LinkImportOps.ImportAsync(r.Url, ctx.RequestAborted));

        // ---- transitions ------------------------------------------------------------------
        // The effect catalog (id, name, category, defaultOn, uniforms) for the picker UI.
        app.MapGet("/transitions", () => Results.Json(TransitionService.Manifest()));
        // Live-preview assets: the composed fragment per effect + the shared vertex shader + two
        // sample frames. The UI compiles the SAME source the native renderer does (WYSIWYG previews).
        app.MapGet("/transitions/frag/{id}", (string id) =>
            TransitionService.ComposedFragment(id) is { } f ? Results.Text(f, "text/plain") : Results.NotFound());
        app.MapGet("/transitions/vert", () =>
            TransitionService.VertSource() is { } v ? Results.Text(v, "text/plain") : Results.NotFound());
        app.MapGet("/transitions/preview/{which}", (string which) =>
            TransitionService.PreviewImagePath(which) is { } p ? Results.File(p, "image/jpeg") : Results.NotFound());

        // ---- screens (multi-monitor) ---------------------------------------------------------
        // API: every screen Liascape has seen, in the carousel's order (Web/ScreenOps.cs); WS `screens-changed` sends it again
        app.MapGet("/screens", () => Results.Json(ScreenOps.View()));
        app.MapPost("/screens/picked", (PickReq r) => ScreenOps.Pick(r.Id) is string err
            ? Results.Json(new { error = err }, statusCode: 400) : Results.Ok());
        app.MapPost("/screens/all", (JsonElement body) => ScreenOps.PatchAll(body) is string err
            ? Results.Json(new { error = err }, statusCode: 400) : Results.Ok());
        app.MapPost("/screens/{id}", (string id, JsonElement body) => ScreenOps.Patch(id, body) switch
        {
            null => Results.Ok(),
            ScreenOps.NoSuchScreen => Results.Json(new { error = ScreenOps.NoSuchScreen }, statusCode: 404),
            var err => Results.Json(new { error = err }, statusCode: 400),
        });

        // ---- playlist ---------------------------------------------------------------------
        // API: `?screen=<id>` = that screen's own bar (absent: All's)
        app.MapGet("/playlist/state", (string? screen) => Results.Json(PlaylistService.LoadState(TargetOf(screen))));
        // PATCH semantics like /settings (JsonMerge): the UI posts the whole playlist bar; a partial body keeps the rest
        app.MapPost("/playlist/state", (JsonElement body, HttpRequest req, string? screen) =>
        {
            var target = TargetOf(screen);
            bool whole;
            try { whole = AppOps.SaveSentState(target, was => JsonMerge.Over(was, body)); }
            catch (JsonException e) { return Results.BadRequest(new { error = e.Message }); }
            // the saving page skips its own echo, every other page re-reads the playlist bar; the saving one too when a trashed
            // item was left out of what it sent (a playlist loaded since the delete shows it as an empty tile)
            EventBus.Broadcast("playlist-changed", new Events.PlaylistChanged(whole ? ClientOf(req) : null, target));
            return Results.Ok();
        });
        app.MapGet("/playlist/names", () => Results.Json(PlaylistService.ListNames()));
        // API: `screen` = the bar whose list it is ("all" or a screen's id)
        // tray-changed: the tray's Playlists lists it (no page hears it: they read /playlist/names themselves)
        app.MapPost("/playlist/save", (SavePlaylistReq r) => { AppOps.SavePlaylist(r.Name, r.Playlist, r.Screen == null ? null : TargetOf(r.Screen)); return Results.Ok(); });
        app.MapPost("/playlist/load", (NameReq r) => Results.Json(AppOps.LoadPlaylist(r.Name)));
        // delete (into the trash, Undo brings it back) and rename (409 when another playlist has the name): AppOps
        app.MapPost("/playlist/delete", (NameReq r) =>
        {
            try
            {
                return AppOps.DeletePlaylist(r.Name) is string name ? Results.Json(new PlaylistDeletedAnswer(name, AppOps.UndoDepth()))
                    : Results.Json(new { error = $"No playlist is saved as \"{r.Name}\"." }, statusCode: 404);
            }
            catch (Exception e) when (e is IOException or UnauthorizedAccessException)
            { return Results.Json(new { error = $"Couldn't delete the playlist \"{r.Name}\": {e.Message}" }, statusCode: 500); }
        });
        app.MapPost("/playlist/rename", (RenamePlaylistReq r) =>
        {
            try
            {
                return AppOps.RenamePlaylist(r.Name, r.NewName, out var name) switch
                {
                    PlaylistService.RenameOutcome.Renamed => Results.Json(new PlaylistRenamedAnswer(name)),
                    PlaylistService.RenameOutcome.Missing => Results.Json(new { error = $"No playlist is saved as \"{r.Name}\"." }, statusCode: 404),
                    PlaylistService.RenameOutcome.Taken => Results.Json(new { error = $"Another playlist is called \"{name}\". Pick another name." }, statusCode: 409),
                    _ => Results.Json(new { error = "Give the playlist a name." }, statusCode: 400),
                };
            }
            // a name longer than a file name may be, a full disk: said, both as they were
            catch (Exception e) when (e is IOException or UnauthorizedAccessException)
            { return Results.Json(new { error = $"Couldn't rename the playlist \"{r.Name}\": {e.Message}" }, statusCode: 500); }
        });
        // API: `screen` = a screen's id (its own playlist) or "all"/absent; `listOf` = whose bar the list is, "all" when a screen
        // following All plays All's (its copy takes that bar's name)
        app.MapPost("/playlist/play", (PlayReq r) => Results.Json(new PlayAnswer(AppOps.PlayPlaylist(r.Paths, r.Settings ?? new(), target: TargetOf(r.Screen), listOf: r.ListOf))));
        app.MapPost("/playlist/play-from", (PlayFromReq r) => Results.Json(new PlayAnswer(AppOps.PlayFrom(r.Paths, r.StartIndex, r.Settings ?? new(), TargetOf(r.Screen), r.ListOf))));
        // a saved playlist into the bar and played (the tray's Playlists, `liascape play-playlist <name>`): 409 {error} = it didn't
        app.MapPost("/playlist/play-named", (NameReq r) => AppOps.PlayNamedPlaylist(r.Name) is string err
            ? Results.Json(new { error = err }, statusCode: 409) : Results.Json(new { ok = true }));
        // what the tray's menu shows (AppOps.TrayState)
        app.MapGet("/tray", () => Results.Json(AppOps.TrayState()));
        // the quick switcher's Enter (`liascape-backend switcher-pick <path>` hands it here while a backend runs: SwitcherOps.Pick)
        app.MapPost("/switcher/pick", (SwitcherPickReq r) => SwitcherOps.Pick(r.Path, r.Playlist, r.OpenedOn) is string err
            ? Results.Json(new { error = err }, statusCode: 409) : Results.Json(new { ok = true }));

        // ---- open externally (file manager / web page) ------------------------------------
        // "Open Page" (xdg-open url) / "Open in File Manager" (reveal → parent dir).
        app.MapPost("/open", (OpenReq r) =>
        {
            // only the shapes the UI sends: an http(s) page (a source's page, Steam's) to the browser, or a library / Workshop
            // item revealed in the file manager. Never a bare path (xdg-open runs a .desktop file, opens anything) or another
            // scheme (file:, custom handlers).
            if (r.Url != null)
            {
                if (!Uri.TryCreate(r.Url, UriKind.Absolute, out var u) || (u.Scheme != "http" && u.Scheme != "https"))
                    return Results.BadRequest(new { error = "only http(s) URLs open" });
                try { Process.Start(new ProcessStartInfo("xdg-open") { ArgumentList = { u.AbsoluteUri }, UseShellExecute = false }); } catch { }
                return Results.Ok();
            }
            if (!r.Reveal || r.Path == null) return Results.BadRequest(new { error = "nothing to open" });
            // Library reveal: resolve the real media (symlink target / scene dir), not the .id/.scene.
            if (!ApiSecurity.MediaAllowed(r.Path) || (r.CopiedSceneDir is { Length: > 0 } c && !ApiSecurity.MediaAllowed(c))
                || (r.WorkshopId is { Length: > 0 } w && !w.All(char.IsAsciiDigit)))
                return Results.Json(new { error = "not a library or Workshop item" }, statusCode: 403);
            try { AppOps.RevealLibraryItem(r.Path, r.IsScene, r.WorkshopId, r.CopiedSceneDir); } catch { }
            return Results.Ok();
        });
        // the sidebar preview's video / GIF / picture in the user's own app: a library video or picture only, by name AND
        // content, its symlinks resolved (ApiSecurity.OpenableMedia) — anything else 403. Guard: scripts/test-item-actions.sh § open
        app.MapPost("/open/media", (PathReq r) => AppOps.OpenMedia(r.Path)
            ? Results.Ok() : Results.Json(new { error = "only a library video or picture opens" }, statusCode: 403));

        // ---- steam / workshop -------------------------------------------------------------
        app.MapGet("/steam/status", () => Results.Json(SteamOps.Status()));
        // the UI expects a Workshop Browse request soon: connect the anonymous session ahead of it (never waits, never fails)
        app.MapPost("/steam/warm", () => Results.Json(new { warm = SteamAnonymous.Warm() }));
        // the open window's heartbeat: how long "Use the Steam app" keeps its Steam connection (Helpers/SteamClientHold.cs);
        // never connects by itself. `beatMs` = when the page beats next
        app.MapPost("/steam/app-presence", () =>
        {
            SteamClientHold.Beat();
            return Results.Json(new AppPresenceAnswer(SteamClientHold.Connected, (int)SteamClientHold.HeartbeatEvery.TotalMilliseconds));
        });
        app.MapPost("/steam/qr/start", () => { SteamOps.StartQr(); return Results.Ok(); });
        app.MapPost("/steam/qr/cancel", () => { SteamOps.CancelQr(); return Results.Ok(); });
        app.MapPost("/steam/signout", () => { SteamOps.SignOut(); return Results.Ok(); });
        // password sign-in: the code steps come over WS (steam-login-code); never log / echo the body (SteamOps)
        app.MapPost("/steam/login", (LoginReq r) =>
            SteamOps.StartPasswordLogin(r.Username, r.TakePassword()) is { } why ? Results.Json(new { error = why }, statusCode: 400) : Results.Ok());
        app.MapPost("/steam/login/code", async (CodeReq r) =>
            await SteamOps.SubmitLoginCode(r.Code) is { } why ? Results.Json(new { error = why }, statusCode: 409) : Results.Ok());
        app.MapPost("/steam/login/cancel", () => { SteamOps.CancelPasswordLogin(); return Results.Ok(); });
        // an action the download mode can't do now (WorkshopDownloader.Blocked) → 400 {error} before anything is trashed,
        // copied, queued or sent, so the CLI / API can't get round the UI's disabled controls. Guard: steam-selftest "action rule"
        static IResult? Refused(WorkshopDownloader.WorkshopAction a) => WorkshopDownloader.Blocked(SettingsService.Load(), a) is { } why
            ? Results.Json(new { error = why }, statusCode: 400) : null;
        static IResult? NoUnsubscribe() => Refused(WorkshopDownloader.WorkshopAction.Unsubscribe);
        // → {batch, unsubscribeInMs, failed, undo}: `failed` and `undo` as /library/trash's (those items stay, and stay subscribed)
        static IResult DeletedFromSource(List<LibraryItem> items, string? client)
        {
            var failed = new List<LibraryItem>();
            var batch = AppOps.DeleteFromSource(items, failed, client);
            return Results.Json(new DeleteFromSourceAnswer(batch, (int)SteamOps.UnsubUndoWindow.TotalMilliseconds, NotRemoved(failed), AppOps.UndoDepth()));
        }
        app.MapPost("/workshop/delete-from-source", (TrashReq r, HttpRequest req) =>
            (r.Items.Any(i => i.WorkshopId != null) ? NoUnsubscribe() : null)
            ?? DeletedFromSource(r.Items, ClientOf(req)));
        app.MapPost("/workshop/drain", () => { SteamOps.DrainNow(); return Results.Ok(); });
        // "Open on Steam" → the item's page in the Steam CLIENT, not the browser — its
        // own route, never /open (http(s) only): a digits-only id becomes steam://url/CommunityFilePage/<id>, nothing else.
        // {ok: false} = the Steam app couldn't be opened → the UI opens the https page in the browser instead. `watch: "favorite"`
        // ("Favourite on Steam", no usable sign-in): its favourite state is watched through the Steam app a few minutes after
        // (Helpers/SteamFavoriteWatch.cs), opened in the Steam app or not; `watching` = a watch started.
        app.MapPost("/steam/open-page", (OpenPageReq r) =>
        {
            if (!WorkshopSubOps.ValidId(r.WorkshopId)) return Results.BadRequest(new { error = "workshopId must be digits" });
            if (r.Watch is not (null or "favorite")) return Results.BadRequest(new { error = "watch must be favorite" });
            bool ok = WorkshopDownloader.OpenInSteamApp(SteamTodo.PageUrl(r.WorkshopId!));
            Console.WriteLine($"workshop: {r.WorkshopId}: Open on Steam — {(ok ? "opened its page in the Steam app" : "the Steam app couldn't be opened")}");
            var s = SettingsService.Load();
            bool watching = r.Watch == "favorite" && !SteamAuthService.HasUsableSignIn(s) && SteamFavoriteWatch.Start(r.WorkshopId!, s);
            return Results.Json(new OpenPageAnswer(ok, watching));
        });
        // how "Download without subscribing" (POST /download {oneOff}) would get an item: {route: "steamapp" | "subscribe" | null, missing}
        // (WorkshopDownloader.OneOffRouteFor) — the Browse sidebar's right-click menu asks as it opens. Local only: no Steam request
        app.MapGet("/workshop/one-off", () => Results.Json(WorkshopDownloader.OneOffRouteFor(SettingsService.Load())));
        // the Browse sidebar's Subscribe / Unsubscribe toggle (Web/WorkshopSubOps.cs)
        app.MapPost("/workshop/state", (IdsReq r) => Results.Json(WorkshopSubOps.State(r.Ids ?? [])));
        app.MapPost("/workshop/subscribe", async (WorkshopIdReq r) =>
            !WorkshopSubOps.ValidId(r.WorkshopId) ? Results.BadRequest(new { error = "workshopId must be digits" })
                : Refused(WorkshopDownloader.WorkshopAction.Subscribe) ?? Results.Json(await WorkshopSubOps.SubscribeAsync(r.WorkshopId!, r.Title)));
        app.MapPost("/workshop/unsubscribe", (WorkshopIdReq r, HttpRequest req) =>
            !WorkshopSubOps.ValidId(r.WorkshopId) ? Results.BadRequest(new { error = "workshopId must be digits" })
                : NoUnsubscribe() ?? Results.Json(WorkshopSubOps.Unsubscribe(r.WorkshopId!, r.Title, ClientOf(req))));
        // "Unsubscribe without deleting": its own route, so nothing that deletes is on its path (WorkshopSubOps.UnsubscribeKeepAsync)
        // the Browse sidebar's creator, favourite and comments (Web/WorkshopSocialOps.cs over Helpers/SteamCommunity.cs)
        app.MapGet("/workshop/creator", (string? id, string? owner, HttpContext ctx) => WorkshopSocialOps.CreatorAsync(id, owner, ctx.RequestAborted));
        app.MapGet("/workshop/author", (string? q, HttpContext ctx) => WorkshopSocialOps.AuthorAsync(q, ctx.RequestAborted));
        app.MapGet("/workshop/favorite", (string? id, HttpContext ctx) => WorkshopSocialOps.FavoriteStateAsync(id, ctx.RequestAborted));
        app.MapPost("/workshop/favorite", (FavoriteReq r, HttpContext ctx) => WorkshopSocialOps.SetFavoriteAsync(r.WorkshopId, r.Favorite, ctx.RequestAborted));
        app.MapGet("/workshop/comments", (string? id, string? owner, int? start, int? count, HttpContext ctx) =>
            WorkshopSocialOps.CommentsAsync(id, owner, start ?? 0, count ?? 10, ctx.RequestAborted));
        app.MapPost("/workshop/comment", (CommentReq r, HttpContext ctx) => WorkshopSocialOps.PostCommentAsync(r.WorkshopId, r.Owner, r.Text, r.Count ?? 10, ctx.RequestAborted));
        // the Library sidebar's stat pills: Steam's current subscriber / favourite counts (the client protocol, not the community site)
        app.MapGet("/workshop/counts", (string? id, HttpContext ctx) => WorkshopSocialOps.CountsAsync(id, ctx.RequestAborted));
        // a Workshop preset's base scene: its id, title and kind from Steam, and its folder when it is in the library
        app.MapGet("/workshop/base", (string? id, HttpContext ctx) => WorkshopSocialOps.BaseAsync(id, ctx.RequestAborted));
        // a scene's presets for the sidebar's Presets row: how many, and the first few the list it opens shows
        app.MapPost("/workshop/presets", (PresetsOfReq r, HttpContext ctx) => WorkshopSocialOps.PresetsOfAsync(r.Id, r.Filter, r.Sort, ctx.RequestAborted));
        // many Workshop items' details at once, from the on-disk details cache (Helpers/WorkshopDetailsCache.cs)
        app.MapPost("/workshop/details", (IdsReq r, HttpContext ctx) => WorkshopSocialOps.DetailsBatchAsync(r.Ids, ctx.RequestAborted));
        // the signed-in account's favourites from its per-account cache (Helpers/WorkshopFavorites.cs); sync=open|check loads them
        app.MapGet("/workshop/my-favorites", (string? sync, HttpContext ctx) => WorkshopSocialOps.MyFavoritesAsync(sync, ctx.RequestAborted));
        app.MapPost("/workshop/unsubscribe-keep", async (WorkshopIdReq r) =>
            !WorkshopSubOps.ValidId(r.WorkshopId) ? Results.BadRequest(new { error = "workshopId must be digits" })
                : NoUnsubscribe() ?? Results.Json(await WorkshopSubOps.UnsubscribeKeepAsync(r.WorkshopId!, r.Title)));
        // the Steam to-do (Web/SteamTodo.cs; .claude/rules/backend/sources-steam.md § Workshop downloads): the pages the user clicks in the Steam app, one at a time
        app.MapGet("/steam-todo", () => Results.Json(SteamTodo.Payload()));
        app.MapPost("/steam-todo/next", () => { SteamTodo.Next(); return Results.Ok(); });
        app.MapPost("/steam-todo/reopen", () => { SteamTodo.Reopen(); return Results.Ok(); });
        app.MapPost("/steam-todo/skip", () => { SteamTodo.Skip(); return Results.Ok(); });
        app.MapPost("/steam-todo/stop", () => { SteamTodo.Stop(); return Results.Ok(); });
        app.MapPost("/steam-todo/use-steam-app", async () => Results.Json(new UseSteamAppAnswer(await SteamTodo.UseSteamAppAsync())));
        app.MapGet("/workshop/queue", () => Results.Json(new QueueAnswer(WorkshopUnsubQueue.SnapshotPending(), WorkshopUnsubQueue.HasPending())));

        // ---- playback ---------------------------------------------------------------------
        // API: `screen` = a screen's id (it gets the wallpaper as its own) or "all"/absent (every screen follows All again)
        app.MapPost("/apply", (ApplyReq r) =>
        {
            if (ScreenOps.ApplyOn(ApplyTarget(r.Screen), r.Path) is string refused)
                return Results.Conflict(new { error = refused });
            return Results.Ok();
        });
        app.MapPost("/stop", () => { PlayerHelper.Stop(); return Results.Ok(); });
        // `liascape <action>` (keybinds) forwarded by the one-shot CLI process (ActionForward): run here, on
        // this backend's own session state, so the UI hears about it. 409 {error} = couldn't run.
        app.MapPost("/action", (ActionReq r, HttpRequest req) =>
        {
            var sw = System.Diagnostics.Stopwatch.StartNew();
            var err = AppOps.RunAction(r.Name, r.Screen, r.Session, out var info);
            if (sw.ElapsedMilliseconds > 500) Console.WriteLine($"/action {r.Name}: {sw.ElapsedMilliseconds} ms");
            int status = err is null ? 200 : AppOps.Actions.Contains(r.Name) ? 409 : 400;
            // scripts/liascape's bash forward asks for the line it prints, with nothing to parse
            if (req.Headers.Accept.ToString().Contains("text/plain", StringComparison.Ordinal))
                return Results.Text(err ?? info ?? "", "text/plain; charset=utf-8", statusCode: status);
            return err is string e ? Results.Json(new { error = e }, statusCode: status) : Results.Json(new { ok = true, message = info });
        });
        // next/prev/random step the library/playlist to pick an item — unplayable scenes (AllowScenes off,
        // the player can't, or crashed and not whitelisted) are skipped (PlayerHelper.IsSkippedPath), but when
        // NOT ONE item is playable (all-scene library) the picker throws instead of handing Apply()
        // an unplayable path. Catch that domain exception here so it's a clear 409, never an
        // unhandled 500 (player-adapter.md § Scenes and loudness: never invent a new skip mechanism).
        // API: `{screen}` = a screen's id (that screen only) or "all"/absent (All's and every screen of its own)
        foreach (var (route, verb) in new[] { ("/next", "next"), ("/prev", "prev"), ("/random", "random") })
            app.MapPost(route, async (HttpRequest req) =>
            {
                try
                {
                    return ScreenOps.Step(TargetOf(await ScreenOfBody(req)), verb) is string refused
                        ? Results.Conflict(new { error = refused }) : Results.Ok();
                }
                catch (InvalidOperationException e) { return Results.Conflict(new { error = e.Message }); }
            });
        app.MapPost("/pause", () => { AppOps.TogglePause(); return Results.Ok(); });
        app.MapPost("/volume", (ValueReq r) =>
        {
            if (r.Delta is int d) AppOps.VolumeKey(d);
            else if (r.Value is int v) PlayerHelper.SetVolume(v);
            return Results.Ok();
        });
        app.MapPost("/mute", (MuteReq r) =>
        {
            if (r.User) PlayerHelper.SetUserMute(r.Value); else if (r.Value) PlayerHelper.SetMute(true); else PlayerHelper.UnmuteAuto();
            AppOps.MuteChanged();
            return Results.Ok();
        });
        app.MapGet("/current", () =>
        {
            // liascape-player: a player that doesn't answer (a stall) still names what it last reported, never "nothing
            // plays" (LiascapePlayerMedia.CurrentPathOrLast)
            var path = Liascape.Player.LiascapePlayerMedia.CurrentPathOrLast();
            bool playing = path != null;
            var byTarget = Liascape.Player.LiascapePlayerMedia.ShownByTarget();
            return Results.Json(new CurrentAnswer
            (
                Path: path,
                // API: All's path (= `path`), and each screen with its own wallpaper → what it shows (null: nothing)
                All: path,
                Screens: byTarget.Where(kv => kv.Key != "all").ToDictionary(kv => kv.Key, kv => kv.Value),
                SceneId: path != null && PlayerHelper.IsScenePath(path) ? Path.GetFileName(path.TrimEnd('/')) : null,
                Playing: playing,
                Timed: Liascape.Player.LiascapePlayerProgram.IsActive,
                Position: PlayerHelper.QueryTimePos(), // the playing video's position → sync the in-app preview
                Keep: Liascape.Player.LiascapePlayerProgram.Kept(), // `liascape toggle-loop-current`: the rotation holds what plays
                Keeps: byTarget.Where(kv => kv.Key != "all").ToDictionary(kv => kv.Key, kv => Liascape.Player.PlayerProgram.For(kv.Key).Kept()), // the same on each of `Screens`
                // the user's pause (`player.paused`; never "pause behind windows", a per-output clock): the in-app
                // background (WallpaperBg) holds still with the wallpaper
                Paused: playing && PlayerHelper.IsPausedNow(),
                // API: why no scene can play here (the scene renderer is missing), else null — every scene card greys with it
                // (store unplayableReasonOf); WS `scenes-blocked` moves it live
                ScenesBlocked: PlayerHelper.ScenesBlockedReason,
                // API: while liascape-player's low-VRAM hold keeps the wallpapers from playing, what the UI says about it
                // ("Stopped: low video memory — 345 MB free, needs 4408 MB"), else null; WS `vram-hold` moves it live
                VramHold: PlayerHelper.VramHoldNow
            ));
        });

        // ---- image proxy + local media ----------------------------------------------------
        // API: browser can't send the Firefox UA / Referer (moewalls needs it) and would hit
        // CORS — proxy remote thumbs/gifs through here. ?u=<url>&r=<referer>
        app.MapGet("/img", async (string u, string? r, HttpContext ctx) =>
        {
            // a proxy for remote previews only: http(s) to a public address (never this machine / the LAN — SSRF)
            if (await ApiSecurity.CheckPublicUrl(u, ctx.RequestAborted, ApiSecurity.MediaLoopbackForTests) is string refused)
            {
                ctx.Response.StatusCode = 403;
                await ctx.Response.WriteAsJsonAsync(new { error = refused });
                return;
            }
            try
            {
                using var msg = new HttpRequestMessage(HttpMethod.Get, u);
                msg.Headers.TryAddWithoutValidation("User-Agent", FirefoxUA);
                if (!string.IsNullOrEmpty(r) && Uri.TryCreate(r, UriKind.Absolute, out var refUri) && refUri.Scheme is "http" or "https") msg.Headers.Referrer = refUri;
                using var resp = await Http.SendAsync(msg, HttpCompletionOption.ResponseHeadersRead);
                ctx.Response.StatusCode = (int)resp.StatusCode;
                // an image or a video, else plain bytes: never another type served from this origin (an HTML page)
                var rct = resp.Content.Headers.ContentType?.ToString();
                ctx.Response.ContentType = rct is null ? "image/jpeg"
                    : rct.StartsWith("image/", StringComparison.OrdinalIgnoreCase) || rct.StartsWith("video/", StringComparison.OrdinalIgnoreCase) ? rct : "application/octet-stream";
                ctx.Response.Headers.CacheControl = "public, max-age=86400";
                await resp.Content.CopyToAsync(ctx.Response.Body);
            }
            catch { ctx.Response.StatusCode = 502; }
        });

        // local library/cache media — only from where the app keeps / finds wallpapers (ApiSecurity.MediaAllowed)
        app.MapGet("/media", (string path) =>
        {
            if (!ApiSecurity.MediaAllowed(path)) return Results.Json(new { error = "not a library path" }, statusCode: 403);
            if (!File.Exists(path)) return Results.NotFound();
            var ct = Mime.TryGetContentType(path, out var t) ? t : "application/octet-stream";
            // Stream a seekable FileStream with range support — <video> sends `Range: bytes=…` and the
            // Results.File(path,…) overload was 500ing on it, so the in-app wallpaper preview wouldn't load.
            var fs = File.OpenRead(path);
            return Results.Stream(fs, ct, enableRangeProcessing: true);
        });

        // A video preview clip (Web/ClipStore.cs): its info for a card's box, or a clip's bytes. ClipStore checks every parameter.
        app.MapGet("/clip", (HttpContext ctx, string? path) => ClipStore.Handle(ctx, path));
        // What each preview quality costs (fps, MB per wallpaper): the caption under Settings' card preview.
        app.MapGet("/clip/qualities", () => Results.Json(new ClipStore.QualitiesAnswer(ClipStore.Qualities())));
        // the page's cards: which are on screen, the sidebar's item, the Library's order, a card's box in device px — the
        // order the previews are made ahead of their cards in (Web/PreviewBackfill.cs)
        app.MapPost("/previews/seen", (PreviewBackfill.SeenBody body) => { PreviewBackfill.Seen(body); return Results.Ok(); });
        // the preview backfill's queue (why it waits, left, done, the card box) and, with ?path=, what that item's card lacks
        app.MapGet("/previews/status", (string? path) => Results.Json(PreviewBackfill.Status(path)));
        // the library's background operations running now, with their counts (the top bar's progress line; WS library-ops)
        app.MapGet("/library/ops", () => Results.Json(LibraryOps.Snapshot()));
        // the Settings tab shows (a quality change waits; renewed while it shows) or was left (the sweep may start)
        app.MapPost("/clip/sweep-hold", (ClipHoldBody body) => { ClipStore.HoldSweep(body.Hold); return Results.Ok(); });
        // The app went inactive with these boxes last seen off screen (shrink clips now 2x wider than they need), or came back.
        app.MapPost("/clip/shrink", (ClipShrinkBody body) =>
        {
            _ = Task.Run(() => ClipStore.SetIdle(body.Idle, body.Items ?? []));
            return Results.Ok();
        });

        // Animated preview (workshop gifs): like library, serve from a LOCAL CACHED FILE with range/length
        // instead of the live /img proxy (chunked, no length) — the live stream can't loop cleanly, so the
        // gif flashed black at the loop seam. Cache once, then serve the stable file → loops smoothly.
        app.MapGet("/anim", async (string u, HttpContext ctx) =>
        {
            try
            {
                var dir = PreviewCacheDir;
                Directory.CreateDirectory(dir);
                bool remote = Uri.TryCreate(u, UriKind.Absolute, out var uri) && (uri.Scheme == "http" || uri.Scheme == "https");

                // LOCAL gif (library/playlist): a raw local .gif flashes black at the fade-from-black loop
                // seam just like a remote one, and /media serves it untrimmed. So trim local gifs the same
                // way (cache keyed on path+mtime). Other local formats (webp/png) → serve as-is via /media.
                if (!remote)
                {
                    if (!ApiSecurity.MediaAllowed(u)) return Results.Json(new { error = "not a library path" }, statusCode: 403);
                    if (!File.Exists(u)) return Results.NotFound();
                    if (!u.EndsWith(".gif", StringComparison.OrdinalIgnoreCase))
                        return Results.Stream(File.OpenRead(u), Mime.TryGetContentType(u, out var lt) ? lt : "image/gif", enableRangeProcessing: true);
                    var trimmed = LocalTrimFile(u);
                    if (!File.Exists(trimmed)) await CardWait(MakeLocalTrim(u));
                    try { File.SetLastAccessTimeUtc(trimmed, DateTime.UtcNow); } catch { }
                    return Results.Stream(File.OpenRead(trimmed), "image/gif", enableRangeProcessing: true);
                }

                var existing = RemoteCached(u);
                if (existing == null)
                {
                    if (await ApiSecurity.CheckPublicUrl(u, ctx.RequestAborted, ApiSecurity.MediaLoopbackForTests) is string refused) return Results.Json(new { error = refused }, statusCode: 403);
                    existing = await RemotePreview(u, ctx.RequestAborted);
                }
                try { File.SetLastAccessTimeUtc(existing, DateTime.UtcNow); } catch { } // touch for LRU
                var ctOut = Mime.TryGetContentType(existing, out var t) ? t : "image/gif";
                return Results.Stream(File.OpenRead(existing), ctOut, enableRangeProcessing: true);
            }
            catch { return Results.StatusCode(502); }
        });

        // Static thumbnail for an animated gif/webp preview: a non-black/white still, so a gif not playing /
        // the loop-gap shows a real frame, not the gif's black frame-0 — and so a gif used as a *static*
        // thumbnail (library items whose only
        // sibling image is the preview gif) doesn't animate on its own. `u` = remote URL OR local path.
        app.MapGet("/still", async (string u, int? w, HttpContext ctx) =>
        {
            try
            {
                // decode-to-size: card layer asks for w=<card px> (small texture); enlarged modal omits w
                // → native still. Bucket to 64px so a handful of cache entries cover all card sizes.
                int width = StillWidth(w);
                var dir = PreviewCacheDir;
                Directory.CreateDirectory(dir);
                bool remote = Uri.TryCreate(u, UriKind.Absolute, out var uri) && (uri.Scheme == "http" || uri.Scheme == "https");
                if (!remote)
                {
                    if (!ApiSecurity.MediaAllowed(u)) return Results.Json(new { error = "not a library path" }, statusCode: 403);
                    if (!File.Exists(u)) return Results.NotFound();
                    await CardWait(PreviewBackfill.FreshCard(u, background: false));
                    var ljpg = LocalStillFile(u, width);
                    if (!File.Exists(ljpg)) await CardWait(MakeLocalStill(u, width));
                    if (!File.Exists(ljpg)) return Results.StatusCode(502);
                    try { File.SetLastAccessTimeUtc(ljpg, DateTime.UtcNow); } catch { }
                    return Results.Stream(File.OpenRead(ljpg), "image/jpeg", enableRangeProcessing: true);
                }
                // remote URLs are immutable: keyed on the URL alone
                var jpg = Path.Combine(dir, UrlHash(u) + (width > 0 ? $"_still{width}.jpg" : "_still.jpg"));
                if (!File.Exists(jpg))
                {
                    if (RemoteCached(u) == null
                        && await ApiSecurity.CheckPublicUrl(u, ctx.RequestAborted, ApiSecurity.MediaLoopbackForTests) is string refused)
                        return Results.Json(new { error = refused }, statusCode: 403);
                    // made from the same one download as the gif /anim serves, as soon as its bytes are in: the gif's trim
                    // only cuts black frames, which the still skips anyway (RemoteFetch.Raw)
                    var src = await RemoteStillSource(u, ctx.RequestAborted);
                    await ExtractOnce(jpg, async () =>
                    {
                        if (File.Exists(jpg)) return; // won the race already
                        if (src.File != null) ExtractStill(src.File, jpg, width);
                        else
                        {
                            // its own copy of the bytes, named after the still (Extracting keeps a cache clear off it): the
                            // download's trim writes, moves and deletes its own files meanwhile
                            var raw = jpg + ".src" + src.Ext;
                            try { await File.WriteAllBytesAsync(raw, src.Bytes!); ExtractStill(raw, jpg, width); }
                            finally { try { File.Delete(raw); } catch { } }
                        }
                        PruneAnimCache(dir, PREVIEW_CACHE_CAP);
                    });
                }
                if (!File.Exists(jpg)) return Results.StatusCode(502);
                try { File.SetLastAccessTimeUtc(jpg, DateTime.UtcNow); } catch { }
                return Results.Stream(File.OpenRead(jpg), "image/jpeg", enableRangeProcessing: true);
            }
            catch { return Results.StatusCode(502); }
        });

        // ---- WebSocket events -------------------------------------------------------------
        app.Map("/events", async (HttpContext ctx) =>
        {
            if (!ctx.WebSockets.IsWebSocketRequest) { ctx.Response.StatusCode = 400; return; }
            var sock = await ctx.WebSockets.AcceptWebSocketAsync();
            var id = Guid.NewGuid();
            EventBus.Add(id, sock);
            var buf = new byte[1024];
            // Kestrel's graceful stop waits for this request to end, and an open page never ends it: a SIGTERMed backend
            // would sit out HostOptions.ShutdownTimeout. Stopping closes the socket from this side (the page answers the
            // close frame, ending the loop below); one that doesn't answer within a second is cut.
            // Guard: scripts/test-backend-stop.sh "ws".
            using var cut = new CancellationTokenSource();
            using var onStop = app.Lifetime.ApplicationStopping.Register(() =>
            {
                _ = EventBus.CloseForStopAsync(id, sock, 500);
                try { cut.CancelAfter(1000); } catch (ObjectDisposedException) { }
            });
            try
            {
                while (sock.State == WebSocketState.Open || sock.State == WebSocketState.CloseSent)
                {
                    var res = await sock.ReceiveAsync(buf, cut.Token);
                    if (res.MessageType == WebSocketMessageType.Close) break;
                }
            }
            catch { }
            finally { EventBus.Remove(id); }
        });
    }

    // a request's `screen`: absent or empty = "all"
    private static string TargetOf(string? screen) => string.IsNullOrEmpty(screen) ? "all" : screen;

    // `screen` of an optional JSON body (a bare POST has none)
    private static async Task<string?> ScreenOfBody(HttpRequest req)
    {
        if (req.ContentLength is 0 or null && !req.Headers.TransferEncoding.Any()) return null;
        try
        {
            using var doc = await JsonDocument.ParseAsync(req.Body);
            return doc.RootElement.ValueKind == JsonValueKind.Object && doc.RootElement.TryGetProperty("screen", out var s)
                && s.ValueKind == JsonValueKind.String ? s.GetString() : null;
        }
        catch (JsonException) { return null; }
    }

    // ---- answers the UI reads (named so api-shapes lists them; the wire is what the fields' names say) ----
    // GET /current: what plays, for the UI's mark and the in-app background
    [ApiShape] public sealed record CurrentAnswer(string? Path, string? All, Dictionary<string, string?> Screens, string? SceneId,
        bool Playing, bool Timed, double? Position, bool Keep, Dictionary<string, bool> Keeps, bool Paused, string? ScenesBlocked, string? VramHold);
    // POST /library/undo (AppOps.Undo); `Paths`: the library items it brought back (none for a Hide's), so the page shows their
    // cards from this answer; `Failed`: the ones it couldn't put back, still in the trash for another Undo
    [ApiShape] public sealed record UndoAnswer(bool Ok, int Count, string? Title, string? Message, string Kind, IReadOnlyList<string> Paths, List<NotRestoredAnswer> Failed, UndoDepthAnswer Undo);
    // `NameTaken`: another item has its name in the library, so it can only come back once that one is gone
    public sealed record NotRestoredAnswer(string VideoPath, string Title, bool NameTaken);
    // POST /library/per-screen: the wallpaper's values as they are now; `Lost`: the change threw some away, and Undo has them
    [ApiShape] public sealed record PerScreenAnswer(int? VolumeOverride, double? SpeedOverride, Dictionary<string, OnScreen>? Screens, bool Lost, UndoDepthAnswer Undo);
    // POST /playlist/play, /playlist/play-from: the refusal's words, null = it plays
    [ApiShape] public sealed record PlayAnswer(string? Message);
    // GET /library/undo-depth, and `undo` in the answer of everything that changes the stack: how many steps Undo can take back,
    // and the version that says which of two counts is the newer (AppOps._undoVersion)
    [ApiShape] public sealed record UndoDepthAnswer(int Depth, long Version);
    // POST /library/trash and /workshop/delete-from-source (/workshop/unsubscribe: WorkshopSubOps.UnsubscribeAnswer); `Failed`:
    // the items that stayed in the library
    [ApiShape] public sealed record TrashAnswer(string Batch, List<NotRemovedAnswer> Failed, UndoDepthAnswer Undo);
    [ApiShape] public sealed record DeleteFromSourceAnswer(string Batch, int UnsubscribeInMs, List<NotRemovedAnswer> Failed, UndoDepthAnswer Undo);
    public sealed record NotRemovedAnswer(string VideoPath, string Title);
    // the page that asked (its X-Liascape-Client id), null for a script, the CLI or the tray
    private static string? ClientOf(HttpRequest req) => req.Headers["X-Liascape-Client"].FirstOrDefault();
    internal static List<NotRemovedAnswer> NotRemoved(List<LibraryItem> failed) => failed.Select(i => new NotRemovedAnswer(i.VideoPath, i.Title)).ToList();
    // GET /hidden and POST /hidden/start-over refused: `Damaged` = the file doesn't parse, so starting over is a way on; false =
    // it couldn't be read for another reason. `File`: where it is.
    [ApiShape] public sealed record HiddenUnreadAnswer(string Error, bool Damaged, string File);
    private static HiddenUnreadAnswer HiddenUnread(string error, bool damaged) => new(error, damaged, Autostart.Shown(HiddenItems.FilePath, Environment.GetFolderPath(Environment.SpecialFolder.UserProfile)));
    // POST /hidden/start-over: as HiddenAnswer; `KeptAs`: the old file's new name, beside the old one
    [ApiShape] public sealed record HiddenStartedOverAnswer(Dictionary<string, HiddenItems.Entry> Library, Dictionary<string, HiddenItems.Entry> Browse, string? KeptAs, UndoDepthAnswer Undo);
    // POST /hidden: HiddenItems.State's two lists, and the Undo stack (a Hide is a step on it)
    [ApiShape] public sealed record HiddenAnswer(Dictionary<string, HiddenItems.Entry> Library, Dictionary<string, HiddenItems.Entry> Browse, UndoDepthAnswer Undo);

    // POST /playlist/delete, /playlist/rename: the name the playlist was / is saved under; a delete is a step on the Undo stack
    [ApiShape] public sealed record PlaylistDeletedAnswer(string Name, UndoDepthAnswer Undo);
    [ApiShape] public sealed record PlaylistRenamedAnswer(string Name);

    // the Steam routes' own small answers
    [ApiShape] public sealed record AppPresenceAnswer(bool Connected, int BeatMs);
    [ApiShape] public sealed record OpenPageAnswer(bool Ok, bool Watching);
    // `Error` null = done: the one refusal answered with 200 (the to-do stays as it was and its panel says why)
    [ApiShape] public sealed record UseSteamAppAnswer(string? Error);
    [ApiShape] public sealed record QueueAnswer(List<string> Pending, bool HasPending);

    // the library's and Settings' own small answers
    [ApiShape] public sealed record QueuedAnswer(int Queued);
    [ApiShape] public sealed record CancelledAnswer(bool Cancelled);
    [ApiShape] public sealed record SyncedAnswer(List<string> Added);
    [ApiShape] public sealed record DurationAnswer(double Seconds);
    [ApiShape] public sealed record CrashClearedAnswer(bool Cleared);
    [ApiShape] public sealed record CrashesClearedAnswer(int Cleared);
    [ApiShape] public sealed record FeaturesAnswer(List<FeatureHealth.Feature> Features);
    [ApiShape] public sealed record CacheSizesAnswer(List<AppOps.CacheSize> Categories);
    [ApiShape] public sealed record CacheClearedAnswer(List<AppOps.CacheCleared> Categories, long FreedBytes, int Count);
    // POST /download, /library/import-link: what they answer instead of the item (skipped in the Steam to-do: `Message`; a link
    // the library already has: `Title`), or beside its fields (`NotApplied`: why it isn't playing)
    [ApiShape] public sealed record ImportedAnswer(
        [property: JsonIgnore(Condition = JsonIgnoreCondition.WhenWritingNull)] bool? Skipped = null,
        [property: JsonIgnore(Condition = JsonIgnoreCondition.WhenWritingNull)] string? Message = null,
        [property: JsonIgnore(Condition = JsonIgnoreCondition.WhenWritingNull)] string? NotApplied = null,
        [property: JsonIgnore(Condition = JsonIgnoreCondition.WhenWritingNull)] bool? Already = null,
        [property: JsonIgnore(Condition = JsonIgnoreCondition.WhenWritingNull)] string? Title = null);
    // POST /library/preset-base: `Reason` = why the preset can't play (LibraryItem.PresetReason), null = it can
    [ApiShape] public sealed record PresetBaseAnswer(bool InLibrary, string? Reason);

    // ---- request DTOs --------------------------------------------------------------------
    [ApiShape] public record BrowseReq(int Source, int Page, string? Query, WorkshopFilter? Filter, WorkshopList? List = null, BrowseSort? Sort = null);
    [ApiShape] public record DetailReq(int Source, WallpaperResult Result);
    [ApiShape] public record PathReq(string Path);
    [ApiShape] public record PresetBaseReq(string Path, string Page);
    // the quick switcher's Enter, with the saved playlist it was picked in, if any, and the screen it opened on (SwitcherOps.Pick)
    [ApiShape] public record SwitcherPickReq(string? Path, string? Playlist, SwitcherOps.OpenedOn? OpenedOn = null);
    // `screen`: "all" (absent) or a screen's id
    [ApiShape] public record ApplyReq(string Path, string? Screen = null);
    [ApiShape] public record PickReq(string? Id);
    [ApiShape] public record OverrideReq(string Path, int? IntValue, double? DoubleValue, string? Place = null);
    [ApiShape] public record PerScreenReq(string Path, bool On);
    // Paths = the item(s) being edited (the per-wallpaper modal); none = whatever is playing. Place: on that place alone.
    [ApiShape] public record PreviewReq(int? Volume, double? Speed, List<string>? Paths = null, bool? Global = null, string? Screen = null, string? Place = null);
    [ApiShape] public record WhitelistReq(string Path, bool Value);
    // Name + Value = set one; Name + Reset = back to its default; Reset alone = every property back to default.
    [ApiShape] public record ScenePropReq(string Path, string? Name = null, System.Text.Json.JsonElement? Value = null, bool Reset = false, string? Place = null);
    [ApiShape] public record ValueReq(int? Delta, int? Value);
    [ApiShape] public record MuteReq(bool User, bool Value);
    [ApiShape] public record TrashReq(List<LibraryItem> Items);
    [ApiShape] public record TrashRestoreReq(List<LibraryTrash.Id>? Items, List<string>? Playlists = null);
    [ApiShape] public record WorkshopIdReq(string? WorkshopId, string? Title = null);
    [ApiShape] public record OpenPageReq(string? WorkshopId, string? Watch = null);
    [ApiShape] public record IdsReq(List<string>? Ids);
    [ApiShape] public record PresetsOfReq(string? Id, WorkshopFilter? Filter, string? Sort);
    [ApiShape] public record HideReq(string? Key, string? Title = null, string? Source = null, System.Text.Json.JsonElement? Card = null);
    [ApiShape] public record HiddenReq(string? Scope, List<HideReq>? Hide = null, List<string>? Unhide = null);
    [ApiShape] public record FavoriteReq(string? WorkshopId, bool Favorite);
    [ApiShape] public record CommentReq(string? WorkshopId, string? Owner, string? Text, int? Count);
    // not a record: a record's ToString prints every property — the password must never be printable
    [ApiShape] public sealed class LoginReq
    {
        public string? Username { get; set; }
        public string? Password { get; set; }
        public string? TakePassword() { var p = Password; Password = null; return p; }
        public override string ToString() => nameof(LoginReq);
    }
    [ApiShape] public record CodeReq(string? Code);
    // OneOff: a Workshop item's "Download without subscribing" (AppOps.DownloadAsync)
    [ApiShape] public record DownloadReq(int Source, WallpaperResult Result, bool Apply, bool OneOff = false, string? Screen = null);
    [ApiShape] public record SavePlaylistReq(string Name, CustomPlaylist Playlist, string? Screen = null);
    [ApiShape] public record NameReq(string Name);
    [ApiShape] public record RenamePlaylistReq(string Name, string NewName);
    // `screen`: a playback command on one screen (`--screen`); absent = the keybind reach. `session`: the compositor of the
    // press, for the focused screen
    [ApiShape] public record ActionReq(string Name, string? Screen = null, FocusedOutput.Session? Session = null);
    [ApiShape] public record PlayReq(List<string> Paths, PlaylistSettings? Settings, string? Screen = null, string? ListOf = null);
    [ApiShape] public record PlayFromReq(List<string> Paths, int StartIndex, PlaylistSettings? Settings, string? Screen = null, string? ListOf = null);
    [ApiShape] public record ImportReq(string Path, string Title);
    [ApiShape] public record LinkReq(string? Url);
    [ApiShape] public record SceneLoudnessReq(List<string>? Paths = null, bool? Force = null);
    [ApiShape] public record ClipHoldBody(bool Hold);
    [ApiShape] public record CacheClearReq(List<string>? Ids = null);
    [ApiShape] public record ClipShrinkBody(bool Idle, List<ClipStore.ShrinkItem>? Items);
    [ApiShape] public record OpenReq(string? Path, string? Url, bool Reveal, bool IsScene = false, string? WorkshopId = null, string? CopiedSceneDir = null);
}
