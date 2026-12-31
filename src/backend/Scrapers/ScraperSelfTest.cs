using System;
using System.Collections.Generic;
using System.IO;
using System.Linq;
using System.Net.Http;
using System.Text.Json;
using System.Text.Json.Nodes;
using System.Text.Json.Serialization;
using System.Threading;
using System.Threading.Tasks;
using Liascape.Helpers;
using Liascape.Models;
using Liascape.Services;
using Liascape.Web;

namespace Liascape.Scrapers;

// hidden `liascape-backend scraper-selftest [<fixtures dir>] [--write]` (PASS/FAIL, exit 1 on a failure): Browse's sources
// against saved pages, never the sites. Each web source runs its own calls (latest, search and its later pages,
// a detail) with every page it asks for answered from `scripts/test-fixtures/scrapers/<site>/` — the trimmed elements its
// parser reads, captured from the site — and the URLs it asked for and what it returned must equal `expected.json`. The
// local Wallpaper Engine folder runs over a copy of `wallpaper-engine/` (fake items: video, scene, preset, the skipped kinds)
// under a private HOME (the GIF thumbnails' cache), and downloads (DownloadHelper) land in a private library: a loopback
// server stands in for the site, beside files on this PC and the fake folder's items; ChildProcess (the GIF stills' and
// imports' ffmpeg) runs small shell commands. `--write` rewrites `expected.json`
// from what the code returns now — only to pin a deliberate change, after reading the diff. A site that changed its
// markup: capture its page again, trim it the same way, and fix the parser until this passes.
public static class ScraperSelfTest
{
    // the selftest's stand-in for the sites: a URL → the page's HTML and the URL it ended at (a redirect); null outside it
    internal static Func<string, (string Html, string FinalUrl)>? Pages;

    private static readonly JsonSerializerOptions Json = new(JsonSerializerDefaults.Web)
    {
        DefaultIgnoreCondition = JsonIgnoreCondition.WhenWritingDefault,
        WriteIndented = true,
    };

    private sealed class Site(string dir)
    {
        public readonly List<string> Asked = [];
        public readonly Dictionary<string, (string File, string? FinalUrl)> Map = new(StringComparer.Ordinal);

        public (string Html, string FinalUrl) Answer(string url)
        {
            Asked.Add(url);
            if (!Map.TryGetValue(url, out var page)) throw new InvalidOperationException($"no fixture page for {url}");
            return (File.ReadAllText(Path.Combine(dir, page.File)), page.FinalUrl ?? url);
        }
    }

    public static int Run(string[] args)
    {
        bool write = args.Contains("--write");
        string? dir = args.FirstOrDefault((a) => !a.StartsWith("--", StringComparison.Ordinal)) ?? FindFixtures();
        if (dir == null || !Directory.Exists(dir))
        {
            Console.Error.WriteLine("scraper-selftest: no fixtures — pass scripts/test-fixtures/scrapers (or run it from the repo)");
            return 2;
        }
        string tmp = Directory.CreateTempSubdirectory("liascape-scraper-selftest-").FullName;
        // the local folder's GIF thumbnails go to ~/.cache, the downloads' library and settings to the XDG dirs: a private
        // HOME and XDG dirs, never the user's
        string home = Directory.CreateDirectory(Path.Combine(tmp, "home")).FullName;
        Environment.SetEnvironmentVariable("HOME", home);
        foreach (var (name, path) in new[] { ("XDG_CONFIG_HOME", ".config"), ("XDG_DATA_HOME", ".local/share"), ("XDG_CACHE_HOME", ".cache") })
            Environment.SetEnvironmentVariable(name, Directory.CreateDirectory(Path.Combine(home, path)).FullName);
        Environment.SetEnvironmentVariable("LIASCAPE_TEST_NO_NETWORK", "1");
        var got = new JsonObject();
        try
        {
            if (!WallpaperEngineScraper.GifThumbCacheDir.StartsWith(tmp, StringComparison.Ordinal))
            {
                Console.Error.WriteLine($"scraper-selftest: refusing — the GIF thumbnail cache ({WallpaperEngineScraper.GifThumbCacheDir}) is not under the private HOME");
                return 2;
            }
            if (!LibraryStore.SourceDir(LibraryStore.Imported).StartsWith(tmp, StringComparison.Ordinal))
            {
                Console.Error.WriteLine($"scraper-selftest: refusing — the library ({LibraryStore.SourceDir(LibraryStore.Imported)}) is not under the private HOME");
                return 2;
            }
            RunAll(dir, tmp, got).GetAwaiter().GetResult();
        }
        finally
        {
            Pages = null;
            try { Directory.Delete(tmp, recursive: true); } catch { }
        }

        string expectedFile = Path.Combine(dir, "expected.json");
        if (write)
        {
            File.WriteAllText(expectedFile, Canonical(got)!.ToJsonString(Json) + "\n");
            Console.WriteLine($"scraper-selftest: wrote {expectedFile} ({got.Count} cases)");
            return 0;
        }
        if (!File.Exists(expectedFile))
        {
            Console.Error.WriteLine($"scraper-selftest: {expectedFile} missing (--write makes it)");
            return 2;
        }
        var expected = JsonNode.Parse(File.ReadAllText(expectedFile))!.AsObject();
        int fails = 0, passes = 0;
        foreach (var name in expected.Select((kv) => kv.Key).Union(got.Select((kv) => kv.Key)))
        {
            string want = Canonical(expected[name])?.ToJsonString(Json) ?? "(no case)";
            string have = Canonical(got[name])?.ToJsonString(Json) ?? "(no case)";
            if (want == have) { passes++; Console.WriteLine($"PASS {name}"); continue; }
            fails++;
            Console.WriteLine($"FAIL {name}");
            var w = want.Split('\n'); var h = have.Split('\n');
            int i = 0;
            while (i < w.Length && i < h.Length && w[i] == h[i]) i++;
            Console.WriteLine($"     expected line {i + 1}: {(i < w.Length ? w[i].Trim() : "(end)")}");
            Console.WriteLine($"     got      line {i + 1}: {(i < h.Length ? h[i].Trim() : "(end)")}");
        }
        Console.WriteLine($"scraper-selftest: {passes} pass, {fails} fail");
        return fails == 0 ? 0 : 1;
    }

    private static string? FindFixtures()
    {
        foreach (var start in new[] { Directory.GetCurrentDirectory(), AppContext.BaseDirectory })
            for (var d = new DirectoryInfo(start); d != null; d = d.Parent)
            {
                string f = Path.Combine(d.FullName, "scripts", "test-fixtures", "scrapers");
                if (Directory.Exists(f)) return f;
            }
        return null;
    }

    private static async Task RunAll(string dir, string tmp, JsonObject got)
    {
        got["providers"] = Node(BrowseSources.All.Where((p) => p is not SteamWorkshopService)
            .Select((p) => new { p.Name, p.SupportsSearch, p.SupportsPagination, p.SupportsSorting, p.SupportsTagFilter, p.PageSizeHint }));

        // motionbgs: the latest list is the site's HTMX fragment; a search either lists matches or redirects to a tag's page
        // (a query that names a tag), and its later pages follow whichever it was
        var mb = new Site(Path.Combine(dir, "motionbgs"));
        mb.Map["https://www.motionbgs.com/hx2/latest/2/"] = ("latest.html", "https://motionbgs.com/hx2/latest/2/");
        mb.Map["https://www.motionbgs.com/search?q=girl%20rain&page=1"] = ("search.html", "https://motionbgs.com/search?q=girl%20rain&page=1");
        mb.Map["https://www.motionbgs.com/search?q=girl%20rain&page=2"] = ("search.html", null);
        mb.Map["https://www.motionbgs.com/search?q=car&page=1"] = ("tag.html", "https://motionbgs.com/tag:car/");
        mb.Map["https://www.motionbgs.com/tag:car/2/"] = ("tag.html", null);
        mb.Map["https://www.motionbgs.com/samurai-girl-rain-lantern"] = ("detail.html", null);
        mb.Map["https://www.motionbgs.com/no-video"] = ("latest.html", null);
        var mbs = new MotionBgsSource();
        await Case(got, mb, "motionbgs latest p2", () => mbs.GetLatestAsync(2));
        await Case(got, mb, "motionbgs search", () => mbs.SearchAsync("girl rain", 1));
        await Case(got, mb, "motionbgs search p2", () => mbs.SearchAsync("girl rain", 2));
        await Case(got, mb, "motionbgs tag", () => mbs.SearchAsync("car", 1));
        await Case(got, mb, "motionbgs tag p2", () => mbs.SearchAsync("car", 2));
        await Case(got, mb, "motionbgs tag p1 again", () => mbs.SearchAsync("car", 1));
        // a later page of a query this backend never searched (it restarted under an open page): page 1 first, to learn
        // whether the query is a tag's
        await Case(got, mb, "motionbgs tag p2, query not seen", () => new MotionBgsSource().SearchAsync("car", 2));
        await Case(got, mb, "motionbgs detail", () => mbs.GetDetailAsync(Result("Samurai Girl With Lantern", "https://www.motionbgs.com/samurai-girl-rain-lantern")));
        await Case(got, mb, "motionbgs detail without video", () => mbs.GetDetailAsync(Result("Broken", "https://www.motionbgs.com/no-video")));

        var mw = new Site(Path.Combine(dir, "moewalls"));
        mw.Map["https://moewalls.com/page/2"] = ("search.html", null);
        mw.Map["https://moewalls.com/page/1/?s=rain"] = ("search.html", null);
        mw.Map["https://moewalls.com/page/3/?s=black%20cat"] = ("search.html", null);
        mw.Map["https://moewalls.com/anime/gojo-and-black-cat-rainy-nights-in-tokyo-jujutsu-kaisen-live-wallpaper/"] = ("detail.html", null);
        mw.Map["https://moewalls.com/no-video/"] = ("search.html", null);
        mw.Map["https://moewalls.com/anime/neon-rain-live-wallpaper/"] = ("detail-unnamed.html", null);
        var mws = new MoewallsSource();
        await Case(got, mw, "moewalls latest p2", () => mws.GetLatestAsync(2));
        await Case(got, mw, "moewalls search", () => mws.SearchAsync("rain", 1));
        await Case(got, mw, "moewalls search p3", () => mws.SearchAsync("black cat", 3));
        await Case(got, mw, "moewalls detail", () => mws.GetDetailAsync(Result("Gojo And Black Cat",
            "https://moewalls.com/anime/gojo-and-black-cat-rainy-nights-in-tokyo-jujutsu-kaisen-live-wallpaper/")));
        await Case(got, mw, "moewalls detail without video", () => mws.GetDetailAsync(Result("Broken", "https://moewalls.com/no-video/")));

        var dh = new Site(Path.Combine(dir, "desktophut"));
        dh.Map["https://www.desktophut.com/category/Animated-Wallpapers?page=2"] = ("search.html", null);
        dh.Map["https://www.desktophut.com/search/rain?page=1"] = ("search.html", null);
        dh.Map["https://www.desktophut.com/search/spider%20man?page=2"] = ("search.html", null);
        dh.Map["https://www.desktophut.com/spider-man-rain-live-wallpaper-caeb"] = ("detail.html", null);
        dh.Map["https://www.desktophut.com/no-video"] = ("search.html", null);
        var dhs = new DesktophutSource();
        await Case(got, dh, "desktophut latest p2", () => dhs.GetLatestAsync(2));
        await Case(got, dh, "desktophut search", () => dhs.SearchAsync("rain", 1));
        await Case(got, dh, "desktophut search p2", () => dhs.SearchAsync("spider man", 2));
        await Case(got, dh, "desktophut detail", () => dhs.GetDetailAsync(Result("Spider-Man Rain",
            "https://www.desktophut.com/spider-man-rain-live-wallpaper-caeb")));
        await Case(got, dh, "desktophut detail without video", () => dhs.GetDetailAsync(Result("Broken", "https://www.desktophut.com/no-video")));

        // an import from a link asks for a page's detail with no card behind it: the name comes from the page itself
        await Case(got, mb, "motionbgs detail from a link", () => mbs.GetDetailAsync(Result("", "https://www.motionbgs.com/samurai-girl-rain-lantern")));
        await Case(got, mw, "moewalls detail from a link", () => mws.GetDetailAsync(Result("",
            "https://moewalls.com/anime/gojo-and-black-cat-rainy-nights-in-tokyo-jujutsu-kaisen-live-wallpaper/")));
        // …and a page that names nothing still gives its wallpaper, named from its address as the dialog named it
        await Case(got, mw, "moewalls detail from a link, its page unnamed", () => mws.GetDetailAsync(Result("", "https://moewalls.com/anime/neon-rain-live-wallpaper/")));
        await Case(got, dh, "desktophut detail from a link", () => dhs.GetDetailAsync(Result("", "https://www.desktophut.com/spider-man-rain-live-wallpaper-caeb")));
        await Wallhaven(Path.Combine(dir, "wallhaven"), got);
        Links(got);
        Sources(got);
        // a /browse's page through the interface: a search only when words were typed…
        await Case(got, mw, "sources: a page, no words", async () => (await mws.PageAsync(2, null)).Count);
        await Case(got, mw, "sources: a page, blank words", async () => (await mws.PageAsync(2, "  ")).Count);
        await Case(got, mw, "sources: a page, words", async () => (await mws.PageAsync(1, "rain")).Count);
        // …and under a hermetic UI test a web source's pages come from LIASCAPE_WEB_SOURCES_FIXTURE, never its site
        string fixture = Path.Combine(tmp, "web-sources.json");
        File.WriteAllText(fixture, """{"Moewalls": [{"title": "Neon Rain", "thumbnailUrl": "", "pageUrl": "https://moewalls.com/a/neon/"}, {"title": "Sun", "thumbnailUrl": "", "pageUrl": "https://moewalls.com/a/sun/"}]}""");
        Environment.SetEnvironmentVariable("LIASCAPE_WEB_SOURCES_FIXTURE", fixture);
        try
        {
            await Case(got, mw, "sources: a fixture's page", async () => TitlesOf(await mws.PageAsync(1, null)));
            await Case(got, mw, "sources: a fixture's search", async () => TitlesOf(await mws.PageAsync(1, "rain")));
            await Case(got, mw, "sources: a fixture's page 2", async () => TitlesOf(await mws.PageAsync(2, null)));
            await Case(got, dh, "sources: a fixture without the source", async () => TitlesOf(await dhs.PageAsync(1, null)));
        }
        finally { Environment.SetEnvironmentVariable("LIASCAPE_WEB_SOURCES_FIXTURE", null); }

        await LeftPages(Path.Combine(dir, "wallhaven"), tmp, got);
        await LocalFolder(Path.Combine(dir, "wallpaper-engine"), tmp, got);
        await Downloads(tmp, got);
        await SharedClientPublicOnly(got);
        await ChildProcesses(tmp, got);
    }

    // Wallhaven: its JSON API answered from `wallhaven/` (trimmed SFW answers captured from the API) — the latest list, a
    // search and its next page, a detail (by its card, by a link alone, a detail asked twice is one call), what every call
    // asks for (SFW only, never a key); then the one limiter every call takes a turn from, on a fake clock: 45 calls a
    // minute, the 46th waits for the first to leave the window; and a 429 from the server waits and asks again instead of
    // failing the page, giving up only after 4.
    private static async Task Wallhaven(string dir, JsonObject got)
    {
        var src = new WallhavenSource();
        string search = WallhavenSource.Api + "/search?";
        const string tail = "&categories=111&purity=100&order=desc";
        var files = new Dictionary<string, string>(StringComparer.Ordinal)
        {
            [search + "sorting=date_added&page=1" + tail] = "latest.json",
            [search + "sorting=toplist&topRange=1w&page=1" + tail] = "toplist.json",
            [search + "q=mountain%20lake&sorting=relevance&page=1" + tail] = "search.json",
            [search + "q=mountain%20lake&sorting=relevance&page=2" + tail] = "search-p2.json",
            [WallhavenSource.Api + "/w/mpk1ky"] = "detail.json",
        };
        var asked = new List<string>();
        // the server's answers: a fixture's file, a URL none names a 404; `busy` 429s first, with `retryAfter` as their
        // Retry-After
        int busy = 0;
        TimeSpan? retryAfter = null;
        (System.Net.HttpStatusCode, string, TimeSpan?) Answer(string url)
        {
            lock (asked) asked.Add(url);
            if (busy > 0) { busy--; return (System.Net.HttpStatusCode.TooManyRequests, """{"error":"Too many requests"}""", retryAfter); }
            return files.TryGetValue(url, out var f) ? (System.Net.HttpStatusCode.OK, File.ReadAllText(Path.Combine(dir, f)), null)
                : (System.Net.HttpStatusCode.NotFound, """{"error":"Nothing here"}""", null);
        }
        // the fake clock: a wait moves it on at once, and is written down
        var start = new DateTime(2026, 1, 1, 0, 0, 0, DateTimeKind.Utc);
        var now = start;
        var waits = new List<double>();
        // `holdInWait`: a hold another call's 429 sets while this one waits for its turn (set once, in the next wait)
        TimeSpan? holdInWait = null;
        CallWindow FakeLimit() => new(45, TimeSpan.FromMinutes(1), () => now, (d, _) =>
        {
            waits.Add(Math.Round(d.TotalSeconds, 3)); now += d;
            if (holdInWait is { } h) { holdInWait = null; WallhavenSource.Limit.Hold(h); }
            return Task.CompletedTask;
        });

        var realLimit = WallhavenSource.Limit;
        WallhavenSource.Answer = Answer;
        try
        {
            async Task Run<T>(string name, Func<Task<T>> call)
            {
                asked.Clear(); waits.Clear(); WallhavenSource.ForgetDetails();
                WallhavenSource.Limit = FakeLimit();
                JsonNode? result;
                try { result = Node(await call()); }
                catch (Exception e) { result = JsonValue.Create("error: " + e.GetType().Name + ": " + e.Message); }
                got[name] = new JsonObject { ["asked"] = Node(asked.ToList()), ["waits"] = Node(waits.ToList()), ["result"] = result };
            }
            await Run("wallhaven latest", () => src.GetLatestAsync(1));
            await Run("wallhaven search", () => src.SearchAsync(" mountain lake ", 1));
            await Run("wallhaven search p2", () => src.SearchAsync("mountain lake", 2));
            // Browse's sort (one menu over every source): Popular asks its toplist over the period, Newest its latest by
            // date_added, and a search is by relevance under either; a /detail's ask leaves the sort as the last /browse set it
            IBrowseSource ib = src;
            async Task<List<WallpaperResult>> Sorted(BrowseSort? sort, string? query, bool browse = true)
            {
                ib.Configure(new SourceAsk(new AppSettings(), Sort: sort, Browse: browse));
                return await ib.PageAsync(1, query);
            }
            await Run("wallhaven popular · week: its toplist", () => Sorted(new BrowseSort("popular", 7), null));
            await Run("wallhaven popular · today, month, year: the toplist's ranges", async () =>
            {
                // (the fake API knows only the week's: the rest answer 404, their asks are what counts)
                foreach (int d in new[] { 1, 30, 90, 180, 365 }) { try { await Sorted(new BrowseSort("popular", d), null); } catch (HttpRequestException) { } }
                return asked.Count;
            });
            await Run("wallhaven popular, a search: by relevance", () => Sorted(new BrowseSort("popular", 7), "mountain lake"));
            await Run("wallhaven popular, then a detail's ask: still the toplist", async () =>
            {
                await Sorted(new BrowseSort("popular", 7), null);
                ib.Configure(new SourceAsk(new AppSettings(), Browse: false));
                return TitlesOf(await ib.PageAsync(1, null));
            });
            await Run("wallhaven newest: its latest", () => Sorted(new BrowseSort("newest", 7), null));
            await Run("wallhaven no sort: its latest", () => Sorted(null, null));
            // an answer that isn't a 2xx or a 429 (a 404 here) is the request's error, never an empty page
            await Run("wallhaven a refused page", () => src.SearchAsync("mountain lake", 3));
            // the sidebar's look at a Browse card: the card's own facts and its full picture, no call (the search named it); the
            // uploader and tags wait for the download
            await Run("wallhaven sidebar look at a Browse card, no call", async () =>
            {
                var card = (await src.GetLatestAsync(1))[2];
                lock (asked) asked.Clear();
                return await src.GetDetailAsync(card);
            });
            // a download asks the API whatever the card says: the uploader and tags, and the file the API names, never the
            // card's posted-back one
            await Run("wallhaven download: the uploader and tags, one call", () => ((IBrowseSource)src).GetDownloadDetailAsync(new WallpaperResult
            {
                Title = "Wallhaven mpk1ky", ThumbnailUrl = "", PageUrl = "https://wallhaven.cc/w/mpk1ky",
                FileUrl = "https://w.wallhaven.cc/full/mp/somewhere-else.jpg",
            }));
            // a card whose file isn't a Wallhaven picture's address: the API answers its look too
            await Run("wallhaven sidebar look at a card naming another host's file", () => src.GetDetailAsync(new WallpaperResult
            {
                Title = "Wallhaven mpk1ky", ThumbnailUrl = "", PageUrl = "https://wallhaven.cc/w/mpk1ky",
                FileUrl = "https://example.com/full/mp/wallhaven-mpk1ky.jpg",
            }));
            await Run("wallhaven detail", () => src.GetDetailAsync(Result("Wallhaven mpk1ky", "https://wallhaven.cc/w/mpk1ky")));
            await Run("wallhaven detail from a link", () => src.GetDetailAsync(Result("", "https://wallhaven.cc/w/mpk1ky")));
            await Run("wallhaven detail asked twice is one call", async () =>
            {
                await src.GetDetailAsync(Result("Wallhaven mpk1ky", "https://wallhaven.cc/w/mpk1ky"));
                return (await src.GetDetailAsync(Result("Wallhaven mpk1ky", "https://wallhaven.cc/w/mpk1ky"))).DownloadUrl;
            });
            await Run("wallhaven detail of a page that isn't a wallpaper's", () => src.GetDetailAsync(Result("", "https://wallhaven.cc/user/someone")));

            // the limiter, shared by every call: 45 go out at once, the 46th waits until the first is a minute old, and no
            // minute ever holds more than 45 (calls asked a second apart, latest lists and details mixed)
            await Run("wallhaven: the limiter, 50 calls a second apart", async () =>
            {
                var sentAt = new List<DateTime>();
                for (int i = 0; i < 50; i++)
                {
                    if (i % 5 == 4) { WallhavenSource.ForgetDetails(); await src.GetDetailAsync(Result("", "https://wallhaven.cc/w/mpk1ky")); }
                    else await src.GetLatestAsync(1);
                    sentAt.Add(now);
                    now += TimeSpan.FromSeconds(1);
                }
                int most = sentAt.Max((t) => sentAt.Count((u) => u >= t && u < t + TimeSpan.FromMinutes(1)));
                int reached;
                lock (asked) { reached = asked.Count; asked.Clear(); } // fifty URLs pin nothing a count doesn't
                return new { calls = sentAt.Count, reachedTheApi = reached, mostInAMinute = most,
                    call46At = (sentAt[45] - start).TotalSeconds, call50At = (sentAt[49] - start).TotalSeconds };
            });
            // a 429: the page still comes, after the back-off (10 s, then 20 s), each retry its own turn from the limiter
            await Run("wallhaven: a 429 twice, then the page", async () => { busy = 2; return TitlesOf(await src.GetLatestAsync(1)); });
            await Run("wallhaven: a 429 every time, given up after 4 asks", async () => { busy = 9; try { return TitlesOf(await src.GetLatestAsync(1)); } finally { busy = 0; } });
            // the last 429 holds the limiter too: the next call waits out its back-off (80 s) instead of asking at once
            await Run("wallhaven: after the last 429, the next call waits", async () =>
            {
                busy = 4;
                try { await src.GetLatestAsync(1); } catch (HttpRequestException) { }
                lock (asked) asked.Clear();
                waits.Clear();
                return TitlesOf(await src.GetLatestAsync(1));
            });
            // a 10-minute hold set while a call waits for the window (a full minute of calls) is that call's wait error, never
            // waited out: the limiter looks again after every wait
            await Run("wallhaven: a long hold set while a call waits its turn is its wait error", async () =>
            {
                for (int i = 0; i < 45; i++) await src.GetLatestAsync(1);
                lock (asked) asked.Clear();
                waits.Clear();
                holdInWait = TimeSpan.FromMinutes(10);
                try { return (object)TitlesOf(await src.GetLatestAsync(1)); } catch (Exception e) { return e.Message; } finally { holdInWait = null; }
            });
            // the server's own Retry-After is waited, not the back-off: 30 s, then the page
            await Run("wallhaven: a 429 with Retry-After 30 s, then the page", async () =>
            {
                busy = 1; retryAfter = TimeSpan.FromSeconds(30);
                try { return TitlesOf(await src.GetLatestAsync(1)); } finally { retryAfter = null; }
            });
            // a Retry-After longer than a request waits (10 min): no retry before it ends, the page's error says how long, and
            // a call meanwhile is refused at once without asking
            await Run("wallhaven: a 429 with Retry-After 10 min is a wait error, and a call meanwhile asks nothing", async () =>
            {
                busy = 1; retryAfter = TimeSpan.FromMinutes(10);
                string first, second;
                try { await src.GetLatestAsync(1); first = "page"; } catch (Exception e) { first = e.Message; } finally { retryAfter = null; }
                int askedFirst;
                lock (asked) { askedFirst = asked.Count; asked.Clear(); }
                try { await src.GetLatestAsync(1); second = "page"; } catch (Exception e) { second = e.Message; }
                return new { first, askedFirst, second };
            });
            // a caller A waits 60 s for the window (45 calls in it) holding the turn, and a 10-minute hold is set meanwhile: a
            // new caller B is refused at once, not queued behind A for up to a minute (A's wait never ends here: B's answer
            // comes while A still waits, within a real 5 s)
            await Run("wallhaven: a long hold is refused before a caller waits behind another's turn", async () =>
            {
                var clock = start;
                var release = new TaskCompletionSource();
                var win = new CallWindow(45, TimeSpan.FromMinutes(1), () => clock, async (_, ct) => await release.Task.WaitAsync(ct));
                for (int i = 0; i < 45; i++) await win.TakeAsync(TimeSpan.FromMinutes(2), CancellationToken.None);
                var a = win.TakeAsync(TimeSpan.FromMinutes(2), CancellationToken.None); // waits for the window, holds the turn
                win.Hold(TimeSpan.FromMinutes(10));
                var b = win.TakeAsync(TimeSpan.FromMinutes(2), CancellationToken.None);
                var first = await Task.WhenAny(b, Task.Delay(TimeSpan.FromSeconds(5)));
                var bAnswered = first == b ? (await b)?.TotalMinutes : null;
                release.SetResult();
                var aAnswer = (await a)?.TotalMinutes;
                return $"B {(first == b ? "refused at once" : "queued behind A")}: {bAnswered?.ToString() ?? "no answer"} min; A: {aAnswer} min";
            });
        }
        finally
        {
            WallhavenSource.Answer = null;
            WallhavenSource.Limit = realLimit;
            WallhavenSource.ForgetDetails();
        }
    }

    // A Browse page left before it is in (its request aborted): the source stops its fetch, gives back a turn it waits for,
    // and a page another request waits for too still comes to that one.
    private static async Task LeftPages(string wallhavenDir, string tmp, JsonObject got)
    {
        var none = CancellationToken.None;
        // how a page ended, within a real 5 s: its titles' count, "left", or that it never ended
        static async Task<string> End(Task<List<WallpaperResult>> page)
        {
            if (await Task.WhenAny(page, Task.Delay(TimeSpan.FromSeconds(5))) != page) return "still going";
            try { return $"{(await page).Count} card(s)"; }
            catch (OperationCanceledException) { return "left"; }
            catch (Exception e) { return "error: " + e.GetType().Name; }
        }

        var realLimit = WallhavenSource.Limit;
        var pagesBefore = Pages;
        int asked = 0;
        string latest = File.ReadAllText(Path.Combine(wallhavenDir, "latest.json"));
        WallhavenSource.Answer = (_) => { Interlocked.Increment(ref asked); return (System.Net.HttpStatusCode.OK, latest, null); };
        try
        {
            // every website: a page already left asks its site nothing, its list and a search alike
            Pages = (url) => { Interlocked.Increment(ref asked); return ("<html></html>", url); };
            using (var gone = new CancellationTokenSource())
            {
                gone.Cancel();
                var ends = new JsonObject();
                foreach (var p in BrowseSources.All.OfType<WebSource>())
                {
                    asked = 0;
                    string list = await End(p.PageAsync(1, null, gone.Token)), search = await End(p.PageAsync(2, "rain", gone.Token));
                    ends[p.Name] = $"{list}, {search}, asked {asked}";
                }
                got["left: a page already left asks its site nothing"] = ends;
            }
            Pages = null;

            // a site's page on its way: the server has the request and never answers
            var silent = new System.Net.Sockets.TcpListener(System.Net.IPAddress.Loopback, 0);
            silent.Start();
            try
            {
                using var leave = new CancellationTokenSource();
                async Task<List<WallpaperResult>> Read() { await SitePage.GetAsync($"http://{silent.LocalEndpoint}/", leave.Token); return []; }
                var page = Read();
                using var peer = await silent.AcceptTcpClientAsync().WaitAsync(TimeSpan.FromSeconds(5));
                var s = peer.GetStream();
                var buf = new byte[4096];
                int first = await s.ReadAsync(buf);
                leave.Cancel();
                string end = await End(page);
                bool closed;
                using (var within = new CancellationTokenSource(TimeSpan.FromSeconds(5)))
                    try { while (await s.ReadAsync(buf, within.Token) > 0) { } closed = true; }
                    catch (OperationCanceledException) { closed = false; }
                    catch (IOException) { closed = true; }
                got["left: a site's page on its way is dropped"] = $"request sent: {first > 0}; {end}; connection {(closed ? "closed" : "open")}";
            }
            finally { silent.Stop(); }

            // Wallhaven: 45 calls fill the window, A waits for it holding the turn and B waits behind A. A leaves: B has the
            // turn, and gets its page once the window opens; A's call is never sent
            {
                var clock = new DateTime(2026, 1, 1, 0, 0, 0, DateTimeKind.Utc);
                var opens = new TaskCompletionSource();
                var waiting = new SemaphoreSlim(0);
                WallhavenSource.Limit = new(45, TimeSpan.FromMinutes(1), () => clock, async (d, ct) =>
                {
                    waiting.Release();
                    await opens.Task.WaitAsync(ct);
                    clock += d;
                });
                IBrowseSource wh = new WallhavenSource();
                for (int i = 0; i < 45; i++) await wh.PageAsync(1, null, none);
                asked = 0;
                using var leave = new CancellationTokenSource();
                var a = wh.PageAsync(1, null, leave.Token);
                await waiting.WaitAsync(TimeSpan.FromSeconds(5));
                var b = wh.PageAsync(1, null, none);
                leave.Cancel();
                string aEnd = await End(a);
                bool bHasTurn = await waiting.WaitAsync(TimeSpan.FromSeconds(5));
                opens.SetResult();
                string bEnd = await End(b);
                got["left: a call waiting for Wallhaven's window gives its turn to the next"] =
                    $"A {aEnd}; B {(bHasTurn ? "has the turn" : "still queued")}, then {bEnd}; sent {asked}";
            }

            // The Workshop: page 1 primes page 2, which A and B both ask for while it is on its way. A leaves and B still gets
            // it, from the one fetch; then both leave, which stops it, and the page asked again comes whole
            string fixture = Path.Combine(tmp, "left-steam-cm.json");
            var items = Enumerable.Range(1, 250).Select((i) => new { publishedfileid = (1000 + i).ToString(), title = $"Item {i}", tags = new[] { "Video", "Everyone" } });
            void Slow(int ms) => File.WriteAllText(fixture, JsonSerializer.Serialize(new Dictionary<string, object> { ["@queryDelayMs"] = ms, ["@query"] = items }));
            string? fx = Environment.GetEnvironmentVariable("LIASCAPE_STEAM_CM_FIXTURE");
            Environment.SetEnvironmentVariable("LIASCAPE_STEAM_CM_FIXTURE", fixture);
            var console = Console.Out;
            try
            {
                async Task Shared(string name, bool bLeaves)
                {
                    var log = new StringWriter();
                    Console.SetOut(TextWriter.Synchronized(log));
                    int Answered() => log.ToString().Split('\n').Count((l) => l.Contains("QueryFiles page 2 "));
                    IBrowseSource ws = new SteamWorkshopService();
                    ws.Configure(new SourceAsk(new AppSettings()));
                    Slow(1500);
                    string one = await End(ws.PageAsync(1, "Item", none));
                    log.GetStringBuilder().Clear();
                    using var aLeaves = new CancellationTokenSource();
                    using var bGone = new CancellationTokenSource();
                    var a = ws.PageAsync(2, "Item", aLeaves.Token);
                    var b = ws.PageAsync(2, "Item", bGone.Token);
                    aLeaves.Cancel();
                    string aEnd = await End(a);
                    if (bLeaves) bGone.Cancel();
                    string bEnd = await End(b);
                    if (bLeaves) await Task.Delay(2000); // past the fetch's own answer, had it gone on
                    int fetches = Answered();
                    Slow(0);
                    string again = bLeaves ? "; asked again: " + await End(ws.PageAsync(2, "Item", none)) : "";
                    Console.SetOut(console);
                    got[name] = $"page 1: {one}; A {aEnd}; B {bEnd}; page 2 answered {fetches} time(s){again}";
                }
                await Shared("left: the Workshop's shared page still comes to the request that stays", bLeaves: false);
                await Shared("left: the Workshop's shared page stops with its last request", bLeaves: true);
            }
            finally { Console.SetOut(console); Environment.SetEnvironmentVariable("LIASCAPE_STEAM_CM_FIXTURE", fx); }

            // the local folder's list, left: no items read
            string weDir = Directory.CreateDirectory(Path.Combine(tmp, "left-we", "1")).FullName;
            File.WriteAllText(Path.Combine(weDir, "project.json"), """{"type":"scene","title":"One"}""");
            using (var gone = new CancellationTokenSource())
            {
                IBrowseSource we = new WallpaperEngineService { WorkshopPath = Path.GetDirectoryName(weDir)!, AllowScenes = true };
                string stays = await End(we.PageAsync(1, null, none));
                gone.Cancel();
                got["left: the local folder's list"] = $"stays: {stays}; leaves: {await End(we.PageAsync(1, null, gone.Token))}";
            }
        }
        finally
        {
            Pages = pagesBefore;
            WallhavenSource.Answer = null;
            WallhavenSource.Limit = realLimit;
        }
    }

    // Browse's sources as the API sees them, one interface for all: what /sources lists (with the WE auto-import off and on),
    // which library folder a /download of each lands in, and what each takes from the live settings and a request's filter
    // and list before a /browse or a /detail
    private static void Sources(JsonObject got)
    {
        got["sources: what /sources answers, auto-import off"] = Node(ServerHost.SourcesAnswer(new AppSettings { AutoAddWeWallpapersToLibrary = false }));
        got["sources: what /sources answers, auto-import on"] = Node(ServerHost.SourcesAnswer(new AppSettings { AutoAddWeWallpapersToLibrary = true }));
        // Settings' switch per source: a source with no switch saved takes its own default (every source here needs no
        // setup, so on); a saved one decides either way, the source's own condition (the WE folder's auto-import) still too
        got["sources: switched on with no switch saved"] = Node(BrowseSources.All.ToDictionary((p) => p.Name, (p) => p.SwitchedOn(new AppSettings())));
        var switched = new AppSettings
        {
            AutoAddWeWallpapersToLibrary = false,
            SourcesOn = new() { ["Moewalls"] = false, ["Wallpaper Engine (Workshop)"] = false, ["MotionBgs"] = true, ["Gone"] = false },
        };
        got["sources: what /sources answers, Moewalls and the Workshop switched off"] = Node(ServerHost.SourcesAnswer(switched));
        got["sources: the WE folder switched on, auto-import on"] = BrowseSources.All.Single((p) => p is WallpaperEngineService)
            .AvailableWith(new AppSettings { AutoAddWeWallpapersToLibrary = true, SourcesOn = new() { ["Wallpaper Engine (Local)"] = true } });
        // a POST /settings' switches replace the saved ones as a whole (the UI posts them all); a body without them keeps them
        var saved = new AppSettings { SourcesOn = new() { ["Moewalls"] = false } };
        got["sources: the switches posted over saved ones"] = Node(SettingsService.Merge(saved,
            JsonDocument.Parse("""{"sourcesOn":{"Desktophut":false}}""").RootElement).SourcesOn);
        got["sources: the switches kept by a body without them"] = Node(SettingsService.Merge(saved,
            JsonDocument.Parse("""{"volume":40}""").RootElement).SourcesOn);
        var lib = new JsonObject();
        foreach (var p in BrowseSources.All) lib[p.Name] = p.Library ?? "(its own)";
        got["sources: where each one's downloads land"] = lib;
        // what an import from a link knows of each website: the name the dialog shows and the form of one wallpaper's page
        got["sources: each website's label and page address"] = Node(BrowseSources.Web.ToDictionary((w) => w.Name, (w) => new { w.Label, w.Links }));

        var on = new AppSettings { WorkshopFolder = "/ws", AllowScenes = true };
        var off = new AppSettings { WorkshopFolder = "/ws2", AllowScenes = false };
        var filter = new WorkshopFilter { Sort = "toprated", Include = ["Anime"] };
        var list = new WorkshopList { Kind = "presets", Id = "123" };
        JsonObject Workshop(SteamWorkshopService w) => new()
        {
            ["allowScenes"] = w.AllowScenes, ["allowPresets"] = w.AllowPresets, ["basePath"] = w.WorkshopBasePath,
            ["filter"] = w.Filter.Key(), ["list"] = w.List.Key(),
        };
        JsonObject Local(WallpaperEngineService w) => new()
        {
            ["allowScenes"] = w.AllowScenes, ["allowPresets"] = w.AllowPresets, ["path"] = w.WorkshopPath, ["sort"] = w.SortIndex,
        };
        var ws = new SteamWorkshopService();
        var we = new WallpaperEngineService();
        var steps = new JsonObject();
        ws.Configure(new SourceAsk(on, filter, list));
        we.Configure(new SourceAsk(on, filter, list));
        steps["a browse, scenes on, a filter and a list"] = new JsonObject { ["workshop"] = Workshop(ws), ["local"] = Local(we) };
        // a detail leaves the filter and the list as the last browse set them
        ws.Configure(new SourceAsk(off, Browse: false));
        we.Configure(new SourceAsk(off, Browse: false));
        steps["then a detail, scenes off"] = new JsonObject { ["workshop"] = Workshop(ws), ["local"] = Local(we) };
        // a browse without a list is the whole Workshop again; without a filter the last one stays
        ws.Configure(new SourceAsk(on));
        steps["then a browse with neither"] = new JsonObject { ["workshop"] = Workshop(ws) };
        got["sources: what each takes from the settings and the request"] = steps;
    }

    // What a link pasted into Import names (Helpers/LinkImport.cs, pure): every form of a Workshop item's page, each web
    // source's wallpaper page in the address its Browse cards use, a file by its name, and what is refused (another scheme,
    // a Steam page that isn't an item, a site's listing pages, credentials in the address); an unknown site is left to the
    // answer's Content-Type. Then the stored extension per Content-Type, the names, and which addresses a link may reach.
    private static void Links(JsonObject got)
    {
        JsonNode Mapped(string? text)
        {
            var t = LinkImport.Map(text);
            return new JsonObject
            {
                ["kind"] = t.Kind.ToString(), ["url"] = t.Url.Length > 0 ? t.Url : null, ["workshopId"] = t.WorkshopId,
                ["source"] = t.Source, ["media"] = t.Media, ["error"] = t.Error,
            };
        }
        var map = new JsonObject();
        foreach (var text in new[]
        {
            "https://steamcommunity.com/sharedfiles/filedetails/?id=3042492564",
            "https://steamcommunity.com/workshop/filedetails/?id=3042492564",
            "  http://www.steamcommunity.com/sharedfiles/filedetails?id=3042492564&searchtext=rain#comments ",
            "https://steamcommunity.com/sharedfiles/filedetails/?searchtext=&id=0123",
            "https://steamcommunity.com/sharedfiles/filedetails/?id=abc",
            "https://steamcommunity.com/sharedfiles/filedetails/?id=0",
            "https://steamcommunity.com/sharedfiles/filedetails/?id=123456789012345678901",
            "https://steamcommunity.com/sharedfiles/filedetails/",
            "https://steamcommunity.com/id/someone/myworkshopfiles/",
            "https://steamcommunity.com/app/431960/workshop/",
            "https://moewalls.com/anime/gojo-and-black-cat-rainy-nights-in-tokyo-jujutsu-kaisen-live-wallpaper/",
            "https://www.moewalls.com/anime/gojo-and-black-cat-rainy-nights-in-tokyo-jujutsu-kaisen-live-wallpaper?utm=x",
            "https://moewalls.com/",
            "https://moewalls.com/anime/",
            "https://moewalls.com/page/2/",
            "https://moewalls.com/anime/page/3/",
            "https://moewalls.com/wp-content/uploads/preview/2026/gojo-preview.webm",
            "https://www.desktophut.com/spider-man-rain-live-wallpaper-caeb",
            "http://desktophut.com/spider-man-rain-live-wallpaper-caeb/",
            "https://www.desktophut.com/category/Animated-Wallpapers?page=2",
            "https://www.desktophut.com/search/rain",
            "https://www.motionbgs.com/samurai-girl-rain-lantern",
            "https://motionbgs.com/samurai-girl-rain-lantern",
            "https://www.motionbgs.com/tag:car/",
            "https://www.motionbgs.com/search?q=rain",
            "https://www.motionbgs.com/dl/4k/18",
            "https://www.motionbgs.com/dl",
            "https://wallhaven.cc/w/mpk1ky",
            "https://www.wallhaven.cc/w/mpk1ky?ref=x#top",
            "https://wallhaven.cc/user/someone",
            "https://wallhaven.cc/search?q=lake",
            "https://wallhaven.cc/w/",
            "https://w.wallhaven.cc/full/mp/wallhaven-mpk1ky.jpg",
            "https://media.desktophut.com/previews/spider-man-rain-live-wallpaper-caeb-player.mp4",
            "https://cdn.example.com/walls/Neon%20Rain.WEBM?sig=abc",
            "https://cdn.example.com/a/b/loop.mkv",
            "https://cdn.example.com/a/loop.m4v",
            "https://cdn.example.com/still.JPG",
            "https://cdn.example.com/still.jpeg",
            "https://cdn.example.com/still.png",
            "https://cdn.example.com/still.webp",
            "https://cdn.example.com/cat.gif",
            "https://cdn.example.com/v/abc123",
            "https://www.youtube.com/watch?v=dQw4w9WgXcQ",
            "https://example.com/",
            "https://cdn.example.com/drawing.svg",
            "https://user:secret@cdn.example.com/a.mp4",
            "file:///home/you/Videos/a.mp4",
            "ftp://example.com/a.mp4",
            "steam://url/CommunityFilePage/3042492564",
            "javascript:alert(1)",
            "/home/you/Videos/a.mp4",
            "not a link",
            "",
            null,
        })
            map[text ?? "(null)"] = Mapped(text);
        got["link: what each link names"] = map;

        var ext = new JsonObject();
        foreach (var (ct, url) in new (string?, string)[]
        {
            ("video/mp4", "https://x.test/a"), ("video/webm; charset=binary", "https://x.test/a.mp4"), ("video/x-matroska", "https://x.test/a"),
            ("video/quicktime", "https://x.test/a"), ("video/x-msvideo", "https://x.test/a"), ("video/ogg", "https://x.test/a"),
            ("video/ogg", "https://x.test/a.mkv"), ("image/gif", "https://x.test/a"), ("image/png", "https://x.test/a.jpg"),
            ("image/jpeg", "https://x.test/a"), ("image/webp", "https://x.test/a"), ("image/svg+xml", "https://x.test/a.png"),
            ("image/avif", "https://x.test/a"), ("text/html; charset=utf-8", "https://x.test/a.mp4"), ("application/json", "https://x.test/a.mp4"),
            ("application/octet-stream", "https://x.test/a.webm"), ("application/octet-stream", "https://x.test/a"),
            (null, "https://x.test/a%20b.GIF"), (null, "https://x.test/a"), ("", "https://x.test/a.exe"),
        })
            ext[$"{ct ?? "(none)"} {url}"] = LinkImport.ExtFor(ct, url);
        got["link: the stored extension"] = ext;
        // an address with no media name: the answer's own file name (Content-Disposition) names the kind, unless its type says
        // it is something else
        var named = new JsonObject();
        foreach (var (ct, url, file) in new (string?, string, string?)[]
        {
            ("application/octet-stream", "https://x.test/dl/18", "Wallpaper Loop.webm"), (null, "https://x.test/dl/18", "still.PNG"),
            ("", "https://x.test/dl/18", "notes.txt"), ("application/octet-stream", "https://x.test/a.mkv", "other.mp4"),
            ("text/html", "https://x.test/dl/18", "loop.mp4"), ("video/mp4", "https://x.test/dl/18", "loop.webm"),
        })
            named[$"{ct ?? "(none)"} {url} {file}"] = LinkImport.ExtFor(ct, url, file);
        got["link: the stored extension, by the answer's file name"] = named;

        got["link: names"] = new JsonObject
        {
            ["file"] = LinkImport.TitleFor("https://cdn.example.com/walls/Neon%20Rain.webm?x=1", null),
            ["disposition"] = LinkImport.TitleFor("https://cdn.example.com/v/abc", "\"Sunset Loop.mp4\""),
            ["no name"] = LinkImport.TitleFor("https://cdn.example.com/", null),
            ["moewalls slug"] = LinkImport.SlugTitle("https://moewalls.com/anime/gojo-and-black-cat-rainy-nights-in-tokyo-jujutsu-kaisen-live-wallpaper/"),
            ["desktophut slug"] = LinkImport.SlugTitle("https://www.desktophut.com/spider-man-rain-live-wallpaper-caeb"),
            ["motionbgs slug"] = LinkImport.SlugTitle("https://www.motionbgs.com/samurai-girl-rain-lantern"),
        };

        var reach = new JsonObject();
        foreach (var a in new[] { "93.184.216.34", "2606:2800:220:1:248:1893:25c8:1946", "127.0.0.1", "127.8.9.10", "::1", "::ffff:127.0.0.1",
                     "10.0.0.5", "192.168.1.1", "172.16.0.1", "169.254.169.254", "100.64.0.1", "0.0.0.0", "fe80::1", "fd00::1", "224.0.0.1",
                     // the documentation ranges (TEST-NET-1/2/3, 2001:db8::/32) and NAT64's prefixes, each with a neighbour just outside
                     "192.0.2.10", "192.0.1.255", "192.0.3.0", "198.51.100.7", "198.51.99.255", "198.51.101.0", "203.0.113.9", "203.0.112.255", "203.0.114.0",
                     "2001:db8::1", "2001:db8:ffff::1", "2001:db9::1", "2001:db7:ffff::1", "64:ff9b::808:808", "64:ff9b:1::1", "64:ff9b:2::1", "64:ff9c::1" })
        {
            var ip = System.Net.IPAddress.Parse(a);
            reach[a] = $"{(LinkImport.AddressAllowed(ip, false) ? "public" : "refused")}, tests: {(LinkImport.AddressAllowed(ip, true) ? "allowed" : "refused")}";
        }
        got["link: the addresses a link may reach"] = reach;
    }

    // ChildProcess, which runs the ffmpeg of a GIF still (WallpaperEngineScraper) and of an import: what a tool printed and
    // its exit code; one past its limit killed with its own children and reaped, quickly; one that exits leaving a child
    // that holds its pipe open, given up on at its limit; one that isn't installed; a cancelled caller.
    private static async Task ChildProcesses(string tmp, JsonObject got)
    {
        var answered = await ChildProcess.RunAsync("sh", ["-c", "echo out; echo err >&2; exit 3"], TimeSpan.FromSeconds(10));
        got["child process: what it printed and its exit"] = Node(answered);

        string pidFile = Path.Combine(tmp, "grandchild.pid");
        var clock = System.Diagnostics.Stopwatch.StartNew();
        var late = await ChildProcess.RunAsync("sh", ["-c", $"sleep 30 & echo $! > '{pidFile}'; wait"], TimeSpan.FromMilliseconds(500));
        long took = clock.ElapsedMilliseconds;
        // its own child (the sleep) went with it: gone, or a zombie waiting for init
        string? pid = File.Exists(pidFile) ? File.ReadAllText(pidFile).Trim() : null;
        string? state = null;
        for (int i = 0; pid != null && i < 20; i++)
        {
            state = File.Exists($"/proc/{pid}/stat") ? File.ReadAllText($"/proc/{pid}/stat").Split(") ").LastOrDefault()?[..1] : "gone";
            if (state is "gone" or "Z") break;
            await Task.Delay(50);
        }
        got["child process: past its limit"] = new JsonObject
        {
            ["result"] = Node(late),
            ["killed within 5 s"] = took < 5000,
            ["its child"] = pid == null ? "never started" : state is "gone" or "Z" ? "dead" : $"still running ({state})",
        };

        // a tool that exits at once but leaves a child holding its output pipe open: the pipe never ends while the child
        // lives, so the reads are bounded by the limit too
        string heldFile = Path.Combine(tmp, "pipe-holder.pid");
        clock.Restart();
        var held = await ChildProcess.RunAsync("sh", ["-c", $"sleep 30 & echo $! > '{heldFile}'; exit 0"], TimeSpan.FromMilliseconds(500));
        took = clock.ElapsedMilliseconds;
        // no longer the tool's child once the tool exited (nothing finds it as such), so the test ends it itself
        if (File.Exists(heldFile) && int.TryParse(File.ReadAllText(heldFile).Trim(), out int holder))
            try { System.Diagnostics.Process.GetProcessById(holder).Kill(); } catch (Exception e) when (e is ArgumentException or InvalidOperationException) { }
        got["child process: exits, its child holding the pipe"] = new JsonObject
        {
            ["result"] = Node(held),
            ["returned within 5 s"] = took < 5000,
        };

        got["child process: not installed"] = Node(await ChildProcess.RunAsync(Path.Combine(tmp, "no-such-tool"), [], TimeSpan.FromSeconds(10)));

        using var cancel = new CancellationTokenSource(TimeSpan.FromMilliseconds(300));
        string outcome;
        clock.Restart();
        try { outcome = $"returned {(await ChildProcess.RunAsync("sleep", ["30"], TimeSpan.FromSeconds(60), cancel.Token)).Exit}"; }
        catch (OperationCanceledException) { outcome = clock.ElapsedMilliseconds < 5000 ? "cancelled" : "cancelled late"; }
        got["child process: its caller cancels"] = outcome;
    }

    // A download (DownloadHelper) as /download makes it — a web source's file from a loopback server standing in for the
    // site, a local file, a Wallpaper Engine folder item — into a private library: what was asked of the server (its
    // User-Agent and Referer), what lands in the library (files, links, the index), and the item handed back.
    private static async Task Downloads(string tmp, JsonObject got)
    {
        string ws = Path.Combine(tmp, "workshop"); // LocalFolder's copy of the fixture items
        string lib = Path.GetDirectoryName(LibraryStore.SourceDir(LibraryStore.Imported))!;
        string config = Path.GetDirectoryName(SettingsService.FilePath)!;
        Directory.CreateDirectory(config);
        File.WriteAllText(Path.Combine(config, "settings.json"), JsonSerializer.Serialize(new { WorkshopFolder = ws }));

        int port;
        using (var probe = new System.Net.Sockets.TcpListener(System.Net.IPAddress.Loopback, 0))
        { probe.Start(); port = ((System.Net.IPEndPoint)probe.LocalEndpoint).Port; }
        string site = $"http://127.0.0.1:{port}";
        var files = new Dictionary<string, string>
        {
            ["/files/neon.mp4"] = "neon video bytes", ["/files/clip.webm"] = "webm bytes",
            ["/full/mp/wallhaven-mpk1ky.jpg"] = "jpeg bytes as they came", ["/full/q6/wallhaven-q6xwxd.png"] = "png bytes as they came",
            ["/lg/mp/mpk1ky.jpg"] = "large thumb",
            ["/thumbs/neon.jpg"] = "jpg", ["/thumbs/neon.gif"] = "gif", ["/thumbs/poster"] = "poster", ["/thumbs/still.jpg"] = "still",
        };
        // a picture ffmpeg reads (a 1×1 PNG), for what is made from the picture itself
        var pictures = new Dictionary<string, byte[]>
        {
            ["/full/k7/wallhaven-k7link.png"] = Convert.FromBase64String(
                "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg=="),
        };
        var asked = new List<JsonNode>();
        using var server = new System.Net.HttpListener();
        server.Prefixes.Add(site + "/");
        server.Start();
        _ = Task.Run(async () =>
        {
            while (server.IsListening)
            {
                System.Net.HttpListenerContext c;
                try { c = await server.GetContextAsync(); } catch { return; }
                string path = c.Request.Url!.AbsolutePath;
                string? ua = c.Request.UserAgent;
                lock (asked) asked.Add(new JsonObject
                {
                    ["path"] = path, ["userAgent"] = ua == HttpClientProvider.UserAgent ? "$UA" : ua, ["referer"] = c.Request.Headers["Referer"],
                });
                if (pictures.TryGetValue(path, out var picture) || files.ContainsKey(path))
                {
                    var bytes = picture ?? System.Text.Encoding.UTF8.GetBytes(files[path]);
                    c.Response.ContentLength64 = bytes.Length;
                    await c.Response.OutputStream.WriteAsync(bytes);
                }
                else c.Response.StatusCode = 404;
                c.Response.Close();
            }
        });

        // the library as it is: every entry under it (a link's target, a file's text, a source's index)
        string Rel(string? p) => p == null ? "" : p.Replace(lib, "$LIB").Replace(ws, "$WS").Replace(tmp, "$TMP").Replace(site, "$SITE");
        JsonObject Library()
        {
            var o = new JsonObject();
            if (!Directory.Exists(lib)) return o;
            foreach (var e in Directory.EnumerateFileSystemEntries(lib, "*", new EnumerationOptions { RecurseSubdirectories = true })
                         .Order(StringComparer.Ordinal))
            {
                var fi = new FileInfo(e);
                string key = Rel(e);
                if (fi.LinkTarget != null) o[key] = "-> " + Rel(fi.LinkTarget);
                else if (Directory.Exists(e)) o[key] = "dir";
                else if (Path.GetFileName(e) == "index.json") o[key] = JsonNode.Parse(Rel(File.ReadAllText(e)));
                else if (fi.Length < 64) o[key] = File.ReadAllText(e);
                else o[key] = $"{fi.Length} bytes";
            }
            return o;
        }

        async Task Download(string name, WallpaperDetail d, string thumb = "", string? anim = null, string? sourceId = null,
            bool copy = false, bool ownCopy = false, string? library = null)
        {
            lock (asked) asked.Clear();
            var before = Library();
            double last = -1;
            var progress = new SyncProgress((v) => last = v);
            JsonNode? item;
            try
            {
                var i = await DownloadHelper.DownloadAsync(new DownloadHelper.Request(d, sourceId)
                {
                    ThumbnailUrl = thumb, AnimatedUrl = anim, Library = library, CopyLocalFiles = copy, OwnCopy = ownCopy,
                }, progress, default);
                item = new JsonObject
                {
                    ["title"] = i.Title, ["videoPath"] = Rel(i.VideoPath), ["thumbnailPath"] = Rel(i.ThumbnailPath),
                    ["animatedThumbnailPath"] = Rel(i.AnimatedThumbnailPath), ["sourceId"] = Rel(i.SourceId), ["isScene"] = i.IsScene,
                    ["workshopId"] = i.WorkshopId, ["copiedSceneDir"] = Rel(i.CopiedSceneDir), ["pageUrl"] = i.PageUrl, ["resolution"] = i.Resolution,
                };
            }
            catch (Exception e) { item = JsonValue.Create("error: " + e.GetType().Name); }
            JsonArray requests;
            lock (asked) requests = new JsonArray(asked.Select((a) => a.DeepClone()).ToArray());
            // what the download added or changed
            var changed = new JsonObject();
            foreach (var (key, value) in Library())
                if (!JsonNode.DeepEquals(value, before[key])) changed[key] = value?.DeepClone();
            got[name] = new JsonObject { ["asked"] = requests, ["item"] = item, ["progress"] = last, ["library"] = changed };
        }

        await Download("download: a web source's video", new WallpaperDetail
        {
            Title = "Neon Rain", PreviewUrl = site + "/files/neon.mp4", DownloadUrl = site + "/files/neon.mp4",
            Referrer = "https://moewalls.com/neon-rain/", PageUrl = "https://moewalls.com/neon-rain/", Resolution = "4K",
        }, thumb: site + "/thumbs/neon.jpg", anim: site + "/thumbs/neon.gif", sourceId: "https://moewalls.com/neon-rain/", library: LibraryStore.Moewalls);
        await Download("download: the same title again", new WallpaperDetail
        {
            Title = "Neon Rain", PreviewUrl = "", DownloadUrl = site + "/files/neon.mp4", PageUrl = "https://moewalls.com/neon-rain-2/",
        }, sourceId: "https://moewalls.com/neon-rain-2/", library: LibraryStore.Moewalls);
        // a .webm keeps its extension; a still as the animated preview is none; a thumbnail URL without an extension is a .jpg
        await Download("download: a webm, a still for the gif, a poster without an extension", new WallpaperDetail
        {
            Title = "Clip / Cut", PreviewUrl = "", DownloadUrl = site + "/files/clip.webm",
        }, thumb: site + "/thumbs/poster", anim: site + "/thumbs/still.jpg", sourceId: "https://www.motionbgs.com/clip", library: LibraryStore.MotionBgs);
        await Download("download: the site refuses the file", new WallpaperDetail
        {
            Title = "Gone", PreviewUrl = "", DownloadUrl = site + "/files/gone.mp4",
        }, thumb: site + "/thumbs/neon.jpg", sourceId: "https://www.desktophut.com/gone", library: LibraryStore.Desktophut);
        // a still (Wallhaven's): the picture as it came, a JPEG a JPEG, under a still's name apart from its <key>.jpg thumbnail,
        // and the library lists the item with that still as what plays
        await Download("download: a still, a jpg", new WallpaperDetail
        {
            Title = "Wallhaven mpk1ky", PreviewUrl = site + "/full/mp/wallhaven-mpk1ky.jpg", DownloadUrl = site + "/full/mp/wallhaven-mpk1ky.jpg",
            PageUrl = "https://wallhaven.cc/w/mpk1ky", Resolution = "2048x1366", AuthorName = "an-uploader", Tags = ["lake", "mountains"],
        }, thumb: site + "/lg/mp/mpk1ky.jpg", sourceId: "https://wallhaven.cc/w/mpk1ky", library: LibraryStore.Wallhaven);
        await Download("download: a still, a png", new WallpaperDetail
        {
            Title = "Wallhaven q6xwxd", PreviewUrl = "", DownloadUrl = site + "/full/q6/wallhaven-q6xwxd.png", PageUrl = "https://wallhaven.cc/w/q6xwxd",
        }, sourceId: "https://wallhaven.cc/w/q6xwxd", library: LibraryStore.Wallhaven);
        got["download: a still, as the library lists it"] = LibraryService.LoadOne(LibraryStore.Wallhaven, "Wallhaven mpk1ky") is { } still
            ? new JsonObject
            {
                ["videoPath"] = Rel(still.VideoPath), ["thumbnailPath"] = Rel(still.ThumbnailPath), ["isScene"] = still.IsScene,
                ["authorName"] = still.AuthorName, ["tags"] = Node(still.Tags), ["playsAs"] = Liascape.Player.LiascapePlayerMedia.IsImagePath(still.VideoPath) ? "image" : "video",
            }
            : JsonValue.Create("not listed");
        // a still that comes with no thumbnail address (a Wallhaven page imported from its link: LinkImportOps' card has
        // none) gets its card picture from the picture itself, <key>.jpg as a file import makes it, and the library names it
        {
            lock (asked) asked.Clear();
            var i = await DownloadHelper.DownloadAsync(new DownloadHelper.Request(new WallpaperDetail
            {
                Title = "Wallhaven k7link", PreviewUrl = "", DownloadUrl = site + "/full/k7/wallhaven-k7link.png", PageUrl = "https://wallhaven.cc/w/k7link",
            }, "https://wallhaven.cc/w/k7link") { ThumbnailUrl = "", Library = LibraryStore.Wallhaven }, null, default);
            string thumb = Path.Combine(LibraryStore.SourceDir(LibraryStore.Wallhaven), "Wallhaven k7link", "Wallhaven k7link.jpg");
            byte[] head = File.Exists(thumb) ? File.ReadAllBytes(thumb).Take(3).ToArray() : [];
            JsonArray paths;
            lock (asked) paths = new JsonArray(asked.Select((a) => a["path"]?.DeepClone()).ToArray());
            got["download: a still with no thumbnail address, its card picture from the picture"] = new JsonObject
            {
                ["asked"] = paths,
                ["thumbnailPath"] = Rel(i.ThumbnailPath),
                ["listedThumbnailPath"] = Rel(LibraryService.LoadOne(LibraryStore.Wallhaven, "Wallhaven k7link")?.ThumbnailPath),
                ["stillKept"] = Rel(i.VideoPath),
                ["thumbIsJpeg"] = head.SequenceEqual(new byte[] { 0xFF, 0xD8, 0xFF }),
            };
        }
        // a folder that also holds a `<key>.png` (a still an earlier import wrote under that name): the still beside it is
        // what plays, and the png stays where it is
        {
            string folder = Path.Combine(LibraryStore.SourceDir(LibraryStore.Wallhaven), "Wallhaven mpk1ky"), png = Path.Combine(folder, "Wallhaven mpk1ky.png");
            File.WriteAllText(png, "an earlier import's png");
            got["download: a still beside an earlier import's png"] = new JsonObject
            {
                ["videoPath"] = Rel(LibraryService.LoadOne(LibraryStore.Wallhaven, "Wallhaven mpk1ky")?.VideoPath), ["pngKept"] = File.Exists(png),
            };
            File.Delete(png);
        }
        // a title that leaves no file name ("/" sanitized is "", "." and ".." name a folder that is already there), into a
        // library folder not made yet: a name of its own, never the library folder itself
        await Download("download: a title that is no file name", new WallpaperDetail
        {
            Title = "/", PreviewUrl = "", DownloadUrl = site + "/files/neon.mp4",
        }, sourceId: "https://example.invalid/slash");
        await Download("download: a title of ..", new WallpaperDetail
        {
            Title = "..", PreviewUrl = "", DownloadUrl = site + "/files/neon.mp4",
        }, sourceId: "https://example.invalid/dots");
        // a file on this PC (no Workshop id): linked, or copied under "Copy files instead of linking"
        string own = Path.Combine(tmp, "own");
        Directory.CreateDirectory(own);
        File.WriteAllText(Path.Combine(own, "mine.mp4"), "my video");
        File.WriteAllText(Path.Combine(own, "mine.jpg"), "my still");
        await Download("download: a file on this PC, linked", new WallpaperDetail
        {
            Title = "Mine", PreviewUrl = "", DownloadUrl = Path.Combine(own, "mine.mp4"),
        }, thumb: Path.Combine(own, "mine.jpg"), sourceId: Path.Combine(own, "mine.mp4"));
        await Download("download: a file on this PC, copied", new WallpaperDetail
        {
            Title = "Mine Copied", PreviewUrl = "", DownloadUrl = Path.Combine(own, "mine.mp4"),
        }, thumb: Path.Combine(own, "mine.jpg"), sourceId: Path.Combine(own, "mine.mp4"), copy: true);
        // the Wallpaper Engine folder's items: linked as local/<id>; "Download without subscribing" (ownCopy) the library's own
        // workshop/<id> copy; a folder outside the Wallpaper Engine folder always a copy
        await Download("download: a Wallpaper Engine video", new WallpaperDetail
        {
            Title = "Rain Window", PreviewUrl = "", DownloadUrl = Path.Combine(ws, "1001", "rain.mp4"), WorkshopId = "1001",
        }, sourceId: Path.Combine(ws, "1001"));
        await Download("download: a Wallpaper Engine scene", new WallpaperDetail
        {
            Title = "Forest Scene", PreviewUrl = "", DownloadUrl = Path.Combine(ws, "1006"), WorkshopId = "1006", IsScene = true,
        }, sourceId: Path.Combine(ws, "1006"));
        await Download("download: a Wallpaper Engine scene, its own copy", new WallpaperDetail
        {
            Title = "Forest Scene", PreviewUrl = "", DownloadUrl = Path.Combine(ws, "1006"), WorkshopId = "1006", IsScene = true,
        }, sourceId: Path.Combine(ws, "1006"), ownCopy: true);
        string outside = Path.Combine(tmp, "steam-elsewhere", "1003");
        Directory.CreateDirectory(outside);
        foreach (var f in Directory.GetFiles(Path.Combine(ws, "1003"))) File.Copy(f, Path.Combine(outside, Path.GetFileName(f)));
        await Download("download: a Workshop video outside the Wallpaper Engine folder", new WallpaperDetail
        {
            Title = "Sea Rain Loop", PreviewUrl = "", DownloadUrl = Path.Combine(outside, "sea.mov"), WorkshopId = "1003",
        }, sourceId: "https://steamcommunity.com/sharedfiles/filedetails/?id=1003");
        // a copy that can't be made whole (a file it can't read) leaves no workshop/<id> a later download would keep
        string broken = Path.Combine(tmp, "steam-elsewhere", "1099");
        Directory.CreateDirectory(broken);
        File.WriteAllText(Path.Combine(broken, "project.json"), "{\"type\":\"scene\"}");
        File.WriteAllText(Path.Combine(broken, "scene.pkg"), "locked");
        File.SetUnixFileMode(Path.Combine(broken, "scene.pkg"), UnixFileMode.None);
        await Download("download: a Workshop folder that can't be copied whole", new WallpaperDetail
        {
            Title = "Locked Scene", PreviewUrl = "", DownloadUrl = broken, WorkshopId = "1099", IsScene = true,
        }, sourceId: "https://steamcommunity.com/sharedfiles/filedetails/?id=1099");
        File.SetUnixFileMode(Path.Combine(broken, "scene.pkg"), UnixFileMode.UserRead | UnixFileMode.UserWrite);
        // two downloads of one Workshop item at once (a preset's base fetch beside the user's own): both get the item
        foreach (var (name, ownCopy, made) in new[] { ("linked", false, LibraryStore.Local), ("own copy", true, LibraryStore.Workshop) })
        {
            int errors = 0;
            for (int round = 0; round < 20; round++)
            {
                LibraryService.TryDeleteDir(Path.Combine(LibraryStore.SourceDir(made), "1006"));
                using var start = new Barrier(2);
                var both = Enumerable.Range(0, 2).Select((_) => Task.Run(async () =>
                {
                    start.SignalAndWait();
                    try
                    {
                        await DownloadHelper.DownloadAsync(new DownloadHelper.Request(new WallpaperDetail
                        {
                            Title = "Forest Scene", PreviewUrl = "", DownloadUrl = Path.Combine(ws, "1006"), WorkshopId = "1006", IsScene = true,
                        }, Path.Combine(ws, "1006")) { OwnCopy = ownCopy }, null, default);
                    }
                    catch { Interlocked.Increment(ref errors); }
                })).ToArray();
                await Task.WhenAll(both);
            }
            string item = Path.Combine(LibraryStore.SourceDir(made), "1006");
            got[$"download: two downloads of one Workshop item at once, {name}"] = new JsonObject
            {
                ["errors"] = errors,
                ["item"] = new FileInfo(item).LinkTarget is { } to ? "-> " + Rel(to) : Directory.Exists(item) ? "dir" : "none",
                ["files"] = Directory.Exists(item) ? Directory.GetFiles(item).Length : 0,
            };
        }
        // a link to the user's own folder that takes the name between its choice and its folder (a folder import, an Undo), or
        // while the file is still being fetched: the download goes to the next name or fails, and what the link leads to, and
        // the link, stay as they were
        string theirs = Path.Combine(tmp, "theirs"), imported = LibraryStore.SourceDir(LibraryStore.Imported);
        async Task Meanwhile(string name, string title, Func<Task<string?>> land)
        {
            Directory.CreateDirectory(theirs);
            File.WriteAllText(Path.Combine(theirs, "mine.txt"), "mine");
            string item;
            try { item = Rel(await land()); }
            catch (Exception e) { item = "error: " + e.GetType().Name; }
            finally { LibraryService.BeforeNewDir = null; }
            got["a name taken meanwhile: " + name] = new JsonObject
            {
                ["item"] = item, ["link"] = Rel(new FileInfo(Path.Combine(imported, title)).LinkTarget), ["next"] = Directory.Exists(Path.Combine(imported, title + " (1)")),
                ["theirs"] = new JsonArray(Directory.GetFileSystemEntries(theirs).Order(StringComparer.Ordinal)
                    .Select((f) => (JsonNode?)JsonValue.Create(Path.GetFileName(f) + ": " + File.ReadAllText(f))).ToArray()),
            };
            Directory.Delete(theirs, recursive: true);
        }
        void LinkFirst() => LibraryService.BeforeNewDir = (at) => { LibraryService.BeforeNewDir = null; File.CreateSymbolicLink(at, theirs); };
        async Task<string?> Land(string title, string from, bool copy = false, IProgress<double>? progress = null) =>
            (await DownloadHelper.DownloadAsync(new DownloadHelper.Request(new WallpaperDetail { Title = title, PreviewUrl = "", DownloadUrl = from }, null)
            {
                ThumbnailUrl = Path.Combine(own, "mine.jpg"), CopyLocalFiles = copy,
            }, progress, default)).VideoPath;
        await Meanwhile("a download's", "Taken", () => { LinkFirst(); return Land("Taken", site + "/files/neon.mp4", copy: true); });
        await Meanwhile("a download's that then fails", "Taken Fails", () =>
        {
            File.CreateSymbolicLink(Path.Combine(imported, "Taken Fails"), theirs);
            return Land("Taken Fails", site + "/files/gone.mp4");
        });
        await Meanwhile("a download's, while its file comes", "Taken Later", () => Land("Taken Later", Path.Combine(own, "mine.mp4"), copy: true, new SyncProgress((_) =>
        {
            string at = Path.Combine(imported, "Taken Later");
            if (new FileInfo(at).LinkTarget == null) File.CreateSymbolicLink(at, theirs);
        })));
        await Meanwhile("a link whose target is gone", "Taken Gone", () =>
        {
            File.CreateSymbolicLink(Path.Combine(imported, "Taken Gone"), Path.Combine(tmp, "gone"));
            return Land("Taken Gone", Path.Combine(own, "mine.mp4"), copy: true);
        });
        await Meanwhile("an import's", "Taken Import", async () =>
        {
            LinkFirst();
            return (await ImportService.ImportAsync(Path.Combine(own, "mine.mp4"), "Taken Import"))?.VideoPath;
        });
        server.Stop();
    }

    // The shared HttpClient (the scrapers' pages, the sites' downloads, steamcommunity.com) reaches public addresses only,
    // checked at every connect: with the tests' loopback switch off (neither LIASCAPE_TEST_NO_NETWORK nor
    // LIASCAPE_TEST_MEDIA_LOOPBACK) a request to this machine or the LAN, a name that resolves there, or a redirect to
    // one is refused before any connection; with it on, the fakes this suite and the others point it at work.
    // Guard: scraper-selftest "shared client: …" cases.
    private static async Task SharedClientPublicOnly(JsonObject got)
    {
        int Port()
        {
            using var l = new System.Net.Sockets.TcpListener(System.Net.IPAddress.Loopback, 0);
            l.Start();
            return ((System.Net.IPEndPoint)l.LocalEndpoint).Port;
        }
        // a connection kept from an allowed request is reused without a connect, so each refused one asks a port nothing asked before
        int port = Port(), target = Port(), flipPort = Port(), offPort = Port(), flipTarget = Port();
        using var server = new System.Net.HttpListener();
        server.Prefixes.Add($"http://127.0.0.1:{port}/");
        server.Prefixes.Add($"http://127.0.0.1:{target}/");
        server.Prefixes.Add($"http://127.0.0.1:{flipPort}/");
        server.Prefixes.Add($"http://127.0.0.1:{offPort}/");
        server.Prefixes.Add($"http://127.0.0.1:{flipTarget}/");
        server.Start();
        var served = new List<string>();
        _ = Task.Run(async () =>
        {
            while (server.IsListening)
            {
                System.Net.HttpListenerContext c;
                try { c = await server.GetContextAsync(); } catch { return; }
                int on = c.Request.Url!.Port;
                lock (served) served.Add(on == target || on == flipTarget ? "target" : on == flipPort ? "start" : "site");
                if (c.Request.Url!.AbsolutePath == "/redirect" || on == flipPort)
                {
                    // the start of a redirect puts the switch back off: its second connect (another port) is the one judged
                    if (on == flipPort) Environment.SetEnvironmentVariable("LIASCAPE_TEST_NO_NETWORK", null);
                    c.Response.StatusCode = 302;
                    c.Response.RedirectLocation = $"http://127.0.0.1:{(on == flipPort ? flipTarget : target)}/inside";
                }
                else
                {
                    var bytes = System.Text.Encoding.UTF8.GetBytes("ok");
                    c.Response.ContentLength64 = bytes.Length;
                    await c.Response.OutputStream.WriteAsync(bytes);
                }
                c.Response.Close();
            }
        });

        async Task<string> Get(string url)
        {
            try
            {
                using var stop = new CancellationTokenSource(TimeSpan.FromSeconds(5));
                using var r = await HttpClientProvider.Client.GetAsync(url, stop.Token);
                return $"{(int)r.StatusCode} {await r.Content.ReadAsStringAsync()}".Trim();
            }
            catch (OperationCanceledException) { return "error: no answer in 5 s"; }
            catch (System.Net.Http.HttpRequestException e) { return e.Message.Contains("not a public address") ? "refused: not a public address" : "error: " + e.Message; }
        }
        JsonNode Served()
        {
            lock (served) { var o = new JsonArray(served.Select((x) => (JsonNode?)JsonValue.Create(x)).ToArray()); served.Clear(); return o; }
        }

        string? noNet = Environment.GetEnvironmentVariable("LIASCAPE_TEST_NO_NETWORK"), media = Environment.GetEnvironmentVariable("LIASCAPE_TEST_MEDIA_LOOPBACK");
        try
        {
            // switch on: the fakes work, a redirect to a second fake included
            got["shared client: switch on, a loopback fake answers"] = await Get($"http://127.0.0.1:{port}/page");
            got["shared client: switch on, a redirect to a second fake is followed"] = await Get($"http://127.0.0.1:{port}/redirect");
            Served();

            // switch off: this machine, the LAN, link-local (cloud metadata), a name that resolves to loopback
            Environment.SetEnvironmentVariable("LIASCAPE_TEST_NO_NETWORK", null);
            Environment.SetEnvironmentVariable("LIASCAPE_TEST_MEDIA_LOOPBACK", null);
            foreach (var (name, url) in new[]
            {
                ("loopback", $"http://127.0.0.1:{offPort}/page"), ("a name resolving to loopback", $"http://localhost:{port}/page"),
                ("IPv6 loopback", $"http://[::1]:{port}/page"), ("a private address", "http://10.0.0.1:8080/"),
                ("the LAN", "http://192.168.1.1/"), ("link-local (cloud metadata)", "http://169.254.169.254/latest/meta-data/"),
            })
                got[$"shared client: switch off, {name} is refused"] = await Get(url);
            got["shared client: switch off, nothing reached a server"] = Served();

            // a redirect from a site to this machine: the first hop is let through by the switch (a public host can't be had
            // without a network), which the server puts back off before the client's second connect, to another port
            Environment.SetEnvironmentVariable("LIASCAPE_TEST_NO_NETWORK", "1");
            got["shared client: a redirect to this machine is refused"] = await Get($"http://127.0.0.1:{flipPort}/start");
            got["shared client: a refused redirect reached no second server"] = Served();
        }
        finally
        {
            Environment.SetEnvironmentVariable("LIASCAPE_TEST_NO_NETWORK", noNet);
            Environment.SetEnvironmentVariable("LIASCAPE_TEST_MEDIA_LOOPBACK", media);
            server.Stop();
        }
    }

    // Progress<T> posts to the thread pool; a download's last report must be in before the case reads it
    private sealed class SyncProgress(Action<double> report) : IProgress<double>
    {
        public void Report(double value) => report(value);
    }

    // the GIF still cache's files after `call`, which starts from an empty cache
    private static async Task<List<string>> CachedAfter(Func<Task> call)
    {
        string cache = WallpaperEngineScraper.GifThumbCacheDir;
        if (Directory.Exists(cache)) Directory.Delete(cache, recursive: true);
        await call();
        return Directory.Exists(cache) ? Directory.GetFiles(cache).Select((f) => Path.GetFileName(f)).Order(StringComparer.Ordinal).ToList() : [];
    }

    private static WallpaperResult Result(string title, string page) => new() { Title = title, ThumbnailUrl = "", PageUrl = page };
    private static List<string> TitlesOf(List<WallpaperResult> list) => list.Select((r) => r.Title).ToList();

    private static async Task Case<T>(JsonObject got, Site site, string name, Func<Task<T>> call)
    {
        site.Asked.Clear();
        Pages = site.Answer;
        JsonNode? result;
        try { result = Node(await call()); }
        // a page without what the parser needs fails the call (the route answers it as an error), never an empty URL; a
        // URL no fixture answers is the source asking for the wrong page
        catch (Exception e) { result = JsonValue.Create(e.Message.StartsWith("no fixture page", StringComparison.Ordinal) ? e.Message : "error"); }
        finally { Pages = null; }
        got[name] = new JsonObject { ["asked"] = Node(site.Asked.ToList()), ["result"] = result };
    }

    private static JsonNode? Node<T>(T value) => JsonSerializer.SerializeToNode(value, Json);

    // a copy with every object's keys in name order: a result's fields are a set (the page reads them by name), so the
    // order the serializer writes them in is no part of what is pinned
    private static JsonNode? Canonical(JsonNode? node) => node switch
    {
        JsonObject o => new JsonObject(o.OrderBy((kv) => kv.Key, StringComparer.Ordinal)
            .Select((kv) => KeyValuePair.Create(kv.Key, Canonical(kv.Value)))),
        JsonArray a => new JsonArray(a.Select(Canonical).ToArray()),
        _ => node?.DeepClone(),
    };

    // A video whose only picture is its GIF (needs ffmpeg): the card's still is a frame of it, and the GIF is what it plays. A
    // GIF the Workshop replaced gives another still at another address, the old one gone; a search reads no picture for an
    // item it leaves out.
    private static async Task GifStill(string ws, JsonObject got)
    {
        string dir = Directory.CreateDirectory(Path.Combine(ws, "2001")).FullName, gif = Path.Combine(dir, "preview.gif");
        File.WriteAllText(Path.Combine(dir, "project.json"), """{"type":"video","file":"v.mp4","title":"Grey"}""");
        File.WriteAllText(Path.Combine(dir, "v.mp4"), "");
        var we = new WallpaperEngineService { WorkshopPath = ws };
        async Task<(string Url, byte[] Bytes, bool Plays)> Still(byte shade, int second)
        {
            File.WriteAllBytes(gif, GreyGif(shade));
            File.SetLastWriteTimeUtc(gif, DateTime.UnixEpoch.AddSeconds(1_700_000_000 + second));
            var r = (await we.GetLatestAsync(1)).Single();
            return (r.ThumbnailUrl, r.ThumbnailUrl.EndsWith(".jpg", StringComparison.Ordinal) ? File.ReadAllBytes(r.ThumbnailUrl) : [], r.AnimatedThumbnailUrl == gif);
        }
        File.WriteAllBytes(gif, GreyGif(0x50));
        got["local search caches nothing for the items it leaves out"] = Node(await CachedAfter(() => we.SearchAsync("rain", 1)));
        var a = await Still(0x50, 0);
        var b = await Still(0xb0, 1);
        got["local gif still"] = Node(new
        {
            Jpeg = a.Bytes is [0xff, 0xd8, ..], Plays = a.Plays,
            Replaced = b.Bytes is [0xff, 0xd8, ..] && !b.Bytes.SequenceEqual(a.Bytes), NewAddress = b.Url != a.Url,
            Cached = Directory.GetFiles(WallpaperEngineScraper.GifThumbCacheDir).Length,
        });
        Directory.Delete(WallpaperEngineScraper.GifThumbCacheDir, recursive: true);
    }

    // a 16 x 16 GIF of one shade: its pixels as 8-bit codes, the code table cleared before it would need 9
    private static byte[] GreyGif(byte shade)
    {
        const int side = 16;
        var codes = new List<byte>();
        for (int i = 0; i < side * side; i++) { if (i % 100 == 0) codes.Add(0x80); codes.Add(0); }
        codes.Add(0x81);
        var gif = new List<byte>("GIF89a"u8.ToArray()) { side, 0, side, 0, 0xf6, 0, 0 }; // 0xf6: a palette of 128 colours
        gif.AddRange(Enumerable.Repeat(shade, 128 * 3));
        gif.AddRange([0x2c, 0, 0, 0, 0, side, 0, side, 0, 0, 7]);
        foreach (var block in codes.Chunk(255)) { gif.Add((byte)block.Length); gif.AddRange(block); }
        gif.AddRange([0, 0x3b]);
        return [.. gif];
    }

    // The local Wallpaper Engine folder: a copy of the fixture's items, one at a time in name order (so "date added" sorts
    // them by name), each result's paths written relative to the copy.
    private static async Task LocalFolder(string fixture, string tmp, JsonObject got)
    {
        string ws = Path.Combine(tmp, "workshop");
        Directory.CreateDirectory(ws);
        foreach (var item in Directory.GetDirectories(fixture).OrderBy((d) => Path.GetFileName(d), StringComparer.Ordinal))
        {
            string to = Path.Combine(ws, Path.GetFileName(item));
            Directory.CreateDirectory(to);
            foreach (var f in Directory.GetFiles(item)) File.Copy(f, Path.Combine(to, Path.GetFileName(f)));
            Thread.Sleep(20);
        }
        string cache = WallpaperEngineScraper.GifThumbCacheDir;
        string Rel(string? p) => p == null ? "" : p.Replace(cache, "$CACHE").Replace(ws, "$WS");
        JsonNode Results(List<WallpaperResult> list, bool keepOrder) => Node((keepOrder ? list : list.OrderBy((r) => r.PageUrl, StringComparer.Ordinal).ToList())
            .Select((r) => new
            {
                r.Title, ThumbnailUrl = Rel(r.ThumbnailUrl), AnimatedThumbnailUrl = r.AnimatedThumbnailUrl == null ? null : Rel(r.AnimatedThumbnailUrl),
                PageUrl = Rel(r.PageUrl), r.IsScene, r.IsPreset, r.WorkshopId, HasAddedAt = r.AddedAt != null, r.Tags, r.AgeRating,
            }))!;
        List<string> Titles(List<WallpaperResult> list) => list.Select((r) => r.Title).ToList();

        await GifStill(Path.Combine(tmp, "gif-only"), got);
        var we = new WallpaperEngineService { WorkshopPath = ws };
        got["local videos only"] = Results(await we.GetLatestAsync(1), keepOrder: false);
        we.AllowScenes = true;
        got["local with scenes"] = Results(await we.GetLatestAsync(1), keepOrder: false);
        we.AllowPresets = true;
        got["local with scenes and presets"] = Results(await we.GetLatestAsync(1), keepOrder: false);
        got["local search 'rain'"] = Results(await we.SearchAsync("rain", 1), keepOrder: false);
        got["local search 'RAIN' page 2"] = Results(await we.SearchAsync("RAIN", 2), keepOrder: false);
        for (int sort = 1; sort <= 6; sort++)
        {
            we.SortIndex = sort;
            got[$"local sort {sort}"] = Node(Titles(await we.GetLatestAsync(1)));
        }
        we.SortIndex = 99;
        got["local sort 99 (unknown)"] = Node(Titles(await we.GetLatestAsync(1)).Order(StringComparer.Ordinal).ToList());
        got["local gif cache"] = Node(Directory.Exists(cache)
            ? Directory.GetFiles(cache).Select((f) => Path.GetFileName(f)).Order(StringComparer.Ordinal).ToList() : []);
        got["local missing folder"] = Results(await new WallpaperEngineService { WorkshopPath = Path.Combine(tmp, "nowhere"), AllowScenes = true }.GetLatestAsync(1), keepOrder: true);

        var all = await we.GetLatestAsync(1);
        var details = new JsonObject();
        foreach (var r in all.OrderBy((r) => r.PageUrl, StringComparer.Ordinal))
        {
            var d = await we.GetDetailAsync(r);
            var node = Node(d)!.AsObject();
            foreach (var key in new[] { "previewUrl", "downloadUrl" })
                if (node[key] is JsonValue v) node[key] = Rel(v.GetValue<string>());
            details[r.WorkshopId ?? r.Title] = node;
        }
        got["local details"] = details;
    }
}
