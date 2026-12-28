using System;
using System.Collections.Concurrent;
using System.Collections.Generic;
using System.IO;
using System.Linq;
using System.Net;
using System.Net.Sockets;
using System.Runtime.CompilerServices;
using System.Text;
using System.Text.Json;
using System.Threading;
using System.Threading.Tasks;
using Liascape.Helpers;
using Liascape.Models;
using Liascape.Scrapers;
using SteamKit2;

namespace Liascape.Web;

// hidden `liascape-backend steam-selftest` (PASS/FAIL, exit 1 on a failure): the password sign-in's plumbing — SteamOps'
// endpoints' calls, the WS events, the code steps, errors, cancel, the rate-limit hold, what gets saved, and that the
// password shows up NOWHERE (events, console) — with a scripted sign-in in place of SteamKit2 (never a real Steam account),
// plus unsubscribes by the fallback order without a usable sign-in (one in its Undo window stays queued through a sign-out;
// at the drain the items' pages → the Steam to-do, one page at a time, Next / Open again / Skip / Stop; Undo's re-subscribe
// the same) with a stub `xdg-open` that only records the URL. Needs a private HOME under /tmp or /dev/shm, and
// XDG_CONFIG_HOME, XDG_DATA_HOME, XDG_STATE_HOME and XDG_CACHE_HOME there too where they are set (it writes settings.json,
// workshop_unsub.json, library items, the Steam cooldown and fake Steam folders).
public static class SteamSelfTest
{
    private const string Password = "pw-SELFTEST-c0rrect-h0rse";
    private static readonly ConcurrentQueue<(string Type, string Json)> Events = new();
    private static readonly List<string> Fails = [];

    // where the suites put their private homes: RAM, or /tmp when it is short (scripts/test-tmp.sh)
    private static bool InScratch(string path) =>
        path.StartsWith("/tmp/", StringComparison.Ordinal) || path.StartsWith("/dev/shm/", StringComparison.Ordinal);

    public static int Run()
    {
        // every folder of the user's the backend may write to: the settings (config), the library, where the checks put their
        // items (data), the player's state (state), SteamGate's cooldown, which a check trips (cache). Unset = under HOME.
        // Guard: scripts/test-steam-signin.sh § 1
        string[] xdg = ["XDG_CONFIG_HOME", "XDG_DATA_HOME", "XDG_STATE_HOME", "XDG_CACHE_HOME"];
        if (!InScratch(Environment.GetEnvironmentVariable("HOME") ?? "")
            || xdg.Any(n => Environment.GetEnvironmentVariable(n) is { } p && !InScratch(p)))
        {
            Console.Error.WriteLine($"steam-selftest: refusing — HOME (and {string.Join(", ", xdg)}) must be a private dir under /tmp or /dev/shm");
            return 2;
        }
        // the secret store may talk to a Secret Service: only ever a private one (dbus-run-session's bus under /tmp), never the user's
        string? bus = Environment.GetEnvironmentVariable("DBUS_SESSION_BUS_ADDRESS");
        string run = Environment.GetEnvironmentVariable("XDG_RUNTIME_DIR") ?? "";
        if ((bus != null && !bus.Contains("/tmp/") && !bus.Contains("/dev/shm/")) || (bus == null && !InScratch(run)))
        {
            Console.Error.WriteLine("steam-selftest: refusing — DBUS_SESSION_BUS_ADDRESS (or XDG_RUNTIME_DIR) must be a private one under /tmp or /dev/shm");
            return 2;
        }
        var realOut = Console.Out;
        var captured = new StringWriter();
        Console.SetOut(captured);
        EventBus.Tap = (t, j) => Events.Enqueue((t, j));
        SteamOps.LoginTimeout = TimeSpan.FromSeconds(20);
        try { RunAll().GetAwaiter().GetResult(); }
        catch (Exception e) { Fails.Add($"crashed: {e}"); }
        finally { Console.SetOut(realOut); EventBus.Tap = null; }

        string log = captured.ToString();
        if (log.Contains(Password)) Fails.Add("the password appears in the console output");
        foreach (var v in SecretValues) if (log.Contains(v)) Fails.Add("a secret value appears in the console output");
        foreach (var (t, j) in Events) foreach (var v in SecretValues) if (j.Contains(v)) Fails.Add($"a secret value appears in a WS event ({t})");
        foreach (var (t, j) in Events) if (j.Contains(Password)) Fails.Add($"the password appears in a WS event ({t})");
        string settingsFile = SettingsService.FilePath;
        if (File.Exists(settingsFile) && File.ReadAllText(settingsFile).Contains(Password)) Fails.Add("the password was saved in settings.json");
        Console.WriteLine("--- backend console during the test ---");
        Console.Write(log);
        Console.WriteLine("---");
        foreach (var f in Fails) Console.WriteLine($"FAIL {f}");
        Console.WriteLine(Fails.Count == 0 ? "STEAM-SELFTEST PASS" : $"STEAM-SELFTEST FAIL ({Fails.Count})");
        return Fails.Count == 0 ? 0 : 1;
    }

    private static void Check(bool ok, string what) { if (!ok) Fails.Add(what); else Console.WriteLine($"ok   {what}"); }

    // THE rule (WorkshopDownloader.BlockedFor), per mode × sign-in × action: every action falls back to the item's Steam page,
    // which can't make a one-off, so the only one off is "Subscribe with Steam login"'s one-off without a usable sign-in
    private static void ActionRule()
    {
        foreach (var mode in new[] { "steamapp", "subscribe" })
            foreach (bool signIn in new[] { false, true })
                foreach (var a in Enum.GetValues<WorkshopDownloader.WorkshopAction>())
                {
                    string? want = (mode, signIn, a) == ("subscribe", false, WorkshopDownloader.WorkshopAction.OneOff)
                        ? "Sign in to Steam to download without subscribing" : null;
                    var got = WorkshopDownloader.BlockedFor(mode, signIn, a);
                    Check(got == want, $"action rule: {mode}, sign-in {(signIn ? "usable" : "none")}, {a} → {got ?? "allowed"}");
                }
    }

    // "Download without subscribing"'s route (WorkshopDownloader.OneOffRouteOf), per mode × sign-in: the mode's own way — the
    // Steam client, the sign-in (none signed out: "Sign in to Steam…"; a page can't make one)
    private static void OneOffRoutes()
    {
        foreach (var mode in new[] { "steamapp", "subscribe" })
            foreach (bool signIn in new[] { false, true })
            {
                var r = WorkshopDownloader.OneOffRouteOf(mode, signIn);
                string? want = mode == "steamapp" ? "steamapp" : signIn ? "subscribe" : null;
                bool ok = r.Route == want && (want == null) == (r.Missing != null);
                if (want == null) ok &= r.Missing == "Sign in to Steam to download without subscribing";
                Check(ok, $"one-off route: {mode}, sign-in {(signIn ? "usable" : "none")} → {r.Route ?? "none"} ({r.Missing ?? "-"})");
            }
        // a mode no longer offered (the dropped "steamcmd" and "steampage") or any unknown one reads as the default
        foreach (var stored in new[] { "steamcmd", "steampage", "bogus" })
        {
            var s = JsonSerializer.Deserialize<AppSettings>($$"""{"WorkshopDownloadMode":"{{stored}}"}""")!;
            Check(s.WorkshopDownloadMode == "steamapp", $"stored mode \"{stored}\" reads as {s.WorkshopDownloadMode}, the default");
        }
        Check(new AppSettings().WorkshopDownloadMode == "steamapp", "stored mode: none saved reads as steamapp, the default");
    }

    private static async Task<(string Type, JsonElement Payload)> NextEvent(string? type = null, int ms = 5000)
    {
        var until = DateTime.UtcNow.AddMilliseconds(ms);
        while (DateTime.UtcNow < until)
        {
            while (Events.TryDequeue(out var e))
            {
                if (!e.Type.StartsWith("steam-") && !e.Type.StartsWith("unsub-")) continue;
                if (e.Type == "steam-status" && type != "steam-status") continue; // every sign-out sends one (SteamOps.SignInLost)
                using var d = JsonDocument.Parse(e.Json);
                var p = d.RootElement.GetProperty("payload").Clone();
                if (type == null || e.Type == type) return (e.Type, p);
                Fails.Add($"expected WS {type}, got {e.Type} {e.Json}");
                return (e.Type, p);
            }
            await Task.Delay(20);
        }
        Fails.Add($"no WS {type ?? "event"} within {ms} ms");
        return ("", default);
    }

    private static string Str(JsonElement p, string k) => p.ValueKind == JsonValueKind.Object && p.TryGetProperty(k, out var v) && v.ValueKind == JsonValueKind.String ? v.GetString()! : "";
    private static bool Bool(JsonElement p, string k) => p.ValueKind == JsonValueKind.Object && p.TryGetProperty(k, out var v) && v.ValueKind == JsonValueKind.True;

    private static readonly long Exp = DateTimeOffset.UtcNow.AddDays(200).ToUnixTimeSeconds();
    private static string FakeJwt(ulong sub) =>
        "eyJhbGciOiJFZERTQSJ9." + Convert.ToBase64String(Encoding.UTF8.GetBytes(JsonSerializer.Serialize(new
        { sub = sub.ToString(), exp = Exp, aud = new[] { "web", "community" } })))
            .TrimEnd('=').Replace('+', '-').Replace('/', '_') + ".c2ln";

    private static int _driverCalls;
    private static string? _passwordSeen;

    // A scripted SteamKit2: asks what `kind` says through the prompt, like PollingWaitForResultAsync would.
    private static SteamOps.LoginDriverFn Script(string kind, string rightCode = "ABCDE", Exception? fail = null) =>
        async (user, takePassword, prompt, ct) =>
        {
            Interlocked.Increment(ref _driverCalls);
            _passwordSeen = takePassword();
            try { takePassword(); Fails.Add($"{kind}: the password could be taken twice"); } catch (InvalidOperationException) { }
            if (fail != null) throw fail;
            if (kind is "email" or "device")
            {
                bool retry = false;
                while (true)
                {
                    var code = await prompt.AskCodeAsync(kind, kind == "email" ? "example.com" : null, retry, ct);
                    if (code == rightCode) break;
                    retry = true;
                }
            }
            else if (kind == "confirm")
            {
                var done = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
                prompt.AwaitConfirmation(code => { bool ok = code == rightCode; if (ok) done.TrySetResult(); return Task.FromResult(ok); });
                await done.Task.WaitAsync(ct);
            }
            else if (kind == "hang") await Task.Delay(Timeout.Infinite, ct);
            return (FakeJwt(76561190000000001), 76561190000000001UL, user + "-acct");
        };

    // The favourites cache's rule for a star or unstar set in Liascape against a diff's answer from Steam (which may be a
    // cached, older answer): the edit holds while it is newer than the diff or younger than 10 min; the caller drops it
    // once a diff that started after it agrees, or once it is 10 min old.
    private static void FavouritesMerge()
    {
        var now = DateTime.UtcNow;
        static Dictionary<string, WorkshopFavorites.Edit> E(params (string Id, WorkshopFavorites.Edit E)[] es) => es.ToDictionary((x) => x.Id, (x) => x.E);
        Check(WorkshopFavorites.Merge(["a", "b"], new Dictionary<string, WorkshopFavorites.Edit> { ["c"] = new(true, 5, now) }, diffStarted: 4, now).SequenceEqual(["c", "a", "b"]),
            "favourites merge: a star newer than the diff stays");
        Check(WorkshopFavorites.Merge(["a", "b"], new Dictionary<string, WorkshopFavorites.Edit> { ["c"] = new(true, 3, now.AddMinutes(-2)) }, 4, now).Contains("c"),
            "favourites merge: a later diff without the star keeps it for 10 min");
        Check(!WorkshopFavorites.Merge(["a", "b"], new Dictionary<string, WorkshopFavorites.Edit> { ["c"] = new(true, 3, now.AddMinutes(-11)) }, 4, now).Contains("c"),
            "favourites merge: after 10 min Steam wins");
        Check(!WorkshopFavorites.Merge(["a", "b"], new Dictionary<string, WorkshopFavorites.Edit> { ["a"] = new(false, 5, now) }, 4, now).Contains("a"),
            "favourites merge: an unstar newer than the diff stays");
        Check(WorkshopFavorites.Merge(["a", "b"], E(("b", new(true, 5, now))), 4, now).SequenceEqual(["a", "b"]),
            "favourites merge: a star Steam already lists keeps Steam's place");
        Check(WorkshopFavorites.Merge(["a"], E(("c", new(true, 5, now)), ("d", new(true, 6, now))), 4, now).SequenceEqual(["d", "c", "a"]),
            "favourites merge: two new stars, the newest first");
        Check(WorkshopFavorites.Merge(["a", "b"], E(("a", new(false, 3, now.AddMinutes(-11)))), 4, now).SequenceEqual(["a", "b"]),
            "favourites merge: an unstar after 10 min, Steam still listing it, wins back");
        Check(WorkshopFavorites.Settled(new(true, 3, now), onSteam: true, diffStarted: 4, now),
            "favourites merge: a star dropped once a diff that started after it agrees");
        Check(!WorkshopFavorites.Settled(new(true, 5, now), onSteam: true, diffStarted: 4, now),
            "favourites merge: a star newer than the diff kept, even when it agrees");
        Check(!WorkshopFavorites.Settled(new(true, 3, now.AddMinutes(-2)), onSteam: false, diffStarted: 4, now),
            "favourites merge: a star a later diff lacks kept inside 10 min");
        Check(WorkshopFavorites.Settled(new(false, 3, now.AddMinutes(-11)), onSteam: true, diffStarted: 4, now),
            "favourites merge: an edit dropped after 10 min");
    }

    // A session Steam logs off (its ClientLoggedOff, SteamKit2's LoggedOffCallback) lets go of its connection at once:
    // SteamKit2 keeps the transport open after a logoff, and the foreground thread it runs on, so a logged-off session
    // would hold a stopping backend alive and leave its socket open when the next request opens another session. A stand-in
    // CM on loopback (it accepts the TCP connection and never answers) shows whether the connection goes. The logoff is
    // SteamKit2's own callback (its constructor wants a packet, so made without it), posted the way its handler posts it.
    private static async Task LoggedOffSessionLetsGo()
    {
        const string what = "steam session: Steam's logoff closes its connection at once";
        string? cmVar = Environment.GetEnvironmentVariable("LIASCAPE_STEAM_CM_SERVER");
        var cm = new TcpListener(IPAddress.Loopback, 0);
        cm.Start();
        Environment.SetEnvironmentVariable("LIASCAPE_STEAM_CM_SERVER", cm.LocalEndpoint.ToString());
        try
        {
            var (client, close) = SteamAnonymous.OpenTestSession();
            try
            {
                TcpClient peer;
                try { peer = await cm.AcceptTcpClientAsync().WaitAsync(TimeSpan.FromSeconds(5)); }
                catch (TimeoutException) { Check(false, $"{what} (the session never reached the stand-in, so this proved nothing)"); return; }
                using (peer)
                {
                    var loggedOff = (CallbackMsg)RuntimeHelpers.GetUninitializedObject(typeof(SteamUser.LoggedOffCallback));
                    loggedOff.JobID = JobID.Invalid; // what CallbackMsg's constructor sets: not a job's answer
                    client.PostCallback(loggedOff);
                    Check(await ClosedWithinAsync(peer.GetStream(), TimeSpan.FromSeconds(3)), what);
                }
            }
            finally { close(); }
        }
        finally { cm.Stop(); Environment.SetEnvironmentVariable("LIASCAPE_STEAM_CM_SERVER", cmVar); }
    }

    // A Browse page left while the shared session still connects: the connect goes on for the next request, which finds it
    // instead of opening another (a connect and logon is 1.2–2.6 s), and the turn is given back at once.
    private static async Task LeftCallerKeepsConnect()
    {
        const string what = "steam session: a caller that leaves during the connect leaves it to the next";
        string? cmVar = Environment.GetEnvironmentVariable("LIASCAPE_STEAM_CM_SERVER"), nn = Environment.GetEnvironmentVariable("LIASCAPE_TEST_NO_NETWORK");
        var cm = new TcpListener(IPAddress.Loopback, 0);
        cm.Start();
        Environment.SetEnvironmentVariable("LIASCAPE_STEAM_CM_SERVER", cm.LocalEndpoint.ToString());
        Environment.SetEnvironmentVariable("LIASCAPE_TEST_NO_NETWORK", null); // it refuses the client protocol, this stand-in too
        try
        {
            using CancellationTokenSource a = new(), b = new();
            Task<string?> Ask(CancellationTokenSource leave) => SteamAnonymous.UseAsync((_) => Task.FromResult<string?>("answer"), TimeSpan.FromSeconds(30), leave.Token);
            var first = Ask(a);
            TcpClient peer;
            try { peer = await cm.AcceptTcpClientAsync().WaitAsync(TimeSpan.FromSeconds(5)); }
            catch (TimeoutException) { a.Cancel(); await first; Check(false, $"{what} (the session never reached the stand-in, so this proved nothing)"); return; }
            using (peer)
            {
                a.Cancel();
                bool gaveUp = await Task.WhenAny(first, Task.Delay(3000)) == first;
                var second = Ask(b);
                bool closed = await ClosedWithinAsync(peer.GetStream(), TimeSpan.FromSeconds(1));
                bool another = cm.Pending();
                b.Cancel();
                await second;
                Check(gaveUp && !closed && !another, $"{what} (gave up {gaveUp}, connection closed {closed}, another opened {another})");
            }
            // the stand-in's end closed: the session is dead, and the next real use opens its own
            await Task.Delay(500);
        }
        finally
        {
            cm.Stop();
            Environment.SetEnvironmentVariable("LIASCAPE_STEAM_CM_SERVER", cmVar);
            Environment.SetEnvironmentVariable("LIASCAPE_TEST_NO_NETWORK", nn);
        }
    }

    // true once the other end closed (or reset) the connection within `within`
    private static async Task<bool> ClosedWithinAsync(NetworkStream s, TimeSpan within)
    {
        using var cts = new CancellationTokenSource(within);
        var buf = new byte[4096];
        try { while (await s.ReadAsync(buf, cts.Token) > 0) { } return true; }
        catch (OperationCanceledException) { return false; }
        catch (IOException) { return true; }
    }

    // The Browse warm-up (SteamAnonymous.Warm) never reaches Steam from a test: while a fixture answers for Steam, or the
    // Workshop fallback is forced, it does nothing at all. This self-test isn't network-isolated, so only those gates run here.
    private static void WarmUp()
    {
        string? fx = Environment.GetEnvironmentVariable("LIASCAPE_STEAM_CM_FIXTURE"), fb = Environment.GetEnvironmentVariable("LIASCAPE_WORKSHOP_FALLBACK");
        try
        {
            Environment.SetEnvironmentVariable("LIASCAPE_WORKSHOP_FALLBACK", null);
            Environment.SetEnvironmentVariable("LIASCAPE_STEAM_CM_FIXTURE", "/nonexistent/steam-cm.json");
            var a = SteamAnonymous.Warm(); var b = SteamAnonymous.Warm();
            Check(a == "test" && b == "test", $"warm-up: a Steam fixture → nothing, every time ({a}, {b})");
            Environment.SetEnvironmentVariable("LIASCAPE_STEAM_CM_FIXTURE", null);
            Environment.SetEnvironmentVariable("LIASCAPE_WORKSHOP_FALLBACK", "1");
            Check(SteamAnonymous.Warm() == "test", "warm-up: the forced Workshop fallback → nothing");
        }
        finally
        {
            Environment.SetEnvironmentVariable("LIASCAPE_STEAM_CM_FIXTURE", fx);
            Environment.SetEnvironmentVariable("LIASCAPE_WORKSHOP_FALLBACK", fb);
        }
    }

    // What the favourites cache reads (with the fixture set by the caller's no-network block): a user's whole list as ids in
    // Steam's order, its total alone, each item's created time / score / children, a details answer's own file, and the
    // signed-in favourites page's ids (its "of N entries" left unread: signed out it leaves mature items out).
    private static async Task UserFileCalls(string dir, TimeSpan t)
    {
        const ulong me = 76561190000000001;
        var t0 = DateTimeOffset.FromUnixTimeSeconds(1780000000).UtcDateTime;
        var expectedOrder = Enumerable.Range(0, 230).Select((i) => 5_000_000_000UL + (ulong)(i * 7 % 230)).ToList();
        var items = expectedOrder.Select((id, i) => i == 0
            ? (object)new Dictionary<string, object> { ["publishedfileid"] = id.ToString(), ["title"] = "first", ["time_created"] = 1780000000,
                ["time_updated"] = 1790000000, ["score"] = 0.75, ["children"] = new[] { "1003" } }
            : new Dictionary<string, object> { ["publishedfileid"] = id.ToString(), ["title"] = $"item {i}" }).ToList();
        var fixture = new Dictionary<string, object>
        {
            ["@userfiles"] = new Dictionary<string, object> { [$"{me}:myfavorites"] = items },
            ["1003"] = new Dictionary<string, object> { ["tags"] = new[] { "Scene" }, ["title"] = "Query Scene", ["time_created"] = 1780000000,
                ["preview_url"] = "https://images.example.invalid/1003.jpg" },
        };
        string file = Path.Combine(dir, "steam-cm-userfiles.json");
        File.WriteAllText(file, JsonSerializer.Serialize(fixture));
        string? was = Environment.GetEnvironmentVariable("LIASCAPE_STEAM_CM_FIXTURE");
        Environment.SetEnvironmentVariable("LIASCAPE_STEAM_CM_FIXTURE", file);
        try
        {
            var ids = await SteamWorkshopDetails.UserFileIdsAsync(me, "myfavorites", t);
            Check(ids?.Ids.Count == 230 && ids.Ids.SequenceEqual(expectedOrder) && ids.Total == 230,
                $"user files: ids only = the whole list in Steam's order, with Steam's total ({ids?.Ids.Count.ToString() ?? "null"} of {ids?.Total.ToString() ?? "null"})");
            // an item that moved up while the pages were read (Steam's order is lastupdated): listed on page 1 and again on
            // page 2, kept once, where it came first
            var dupOrder = Enumerable.Range(0, 1005).Select((i) => 6_000_000_000UL + (ulong)(i == 1002 ? 5 : i)).ToList();
            string dupFile = Path.Combine(dir, "steam-cm-userfiles-dup.json");
            File.WriteAllText(dupFile, JsonSerializer.Serialize(new Dictionary<string, object>
            {
                ["@userfiles"] = new Dictionary<string, object> { [$"{me}:myfavorites"] = dupOrder.Select((id) => new Dictionary<string, object> { ["publishedfileid"] = id.ToString() }).ToList() },
            }));
            Environment.SetEnvironmentVariable("LIASCAPE_STEAM_CM_FIXTURE", dupFile);
            var dup = await SteamWorkshopDetails.UserFileIdsAsync(me, "myfavorites", t);
            Environment.SetEnvironmentVariable("LIASCAPE_STEAM_CM_FIXTURE", file);
            Check(dup?.Ids.Count == 1004 && dup.Ids.SequenceEqual(dupOrder.Distinct()) && dup.Total == 1005,
                $"user files: ids only across pages, an id listed twice kept once in its first place ({dup?.Ids.Count.ToString() ?? "null"} of {dup?.Total.ToString() ?? "null"})");
            var total = await SteamWorkshopDetails.UserFilesTotalAsync(me, "myfavorites", t);
            Check(total == 230, $"user files: total only ({total?.ToString() ?? "null"})");
            var page = await SteamWorkshopDetails.UserFilesAsync(me, "myfavorites", "lastupdated", 1, 100, t);
            Check(page != null && page.Items[0].TimeCreated == t0 && page.Items[0].VoteScore == 0.75 && page.Items[0].Children.SequenceEqual(new[] { 1003UL }),
                "user files: created / score / children");
            var d = await SteamWorkshopDetails.GetDetailsAsync([1003]);
            Check(d != null && d[1003].File is { TimeCreated: var c, PreviewUrl: "https://images.example.invalid/1003.jpg", Id: "1003" } && c == t0,
                "details: File carries created / preview");
            Check(SteamCommunity.ParseFavoritesPage(SampleFavoritesPage(65, 1)) is { Ids.Count: 30, Total: null },
                "favourites page: ids parsed, the signed-out total left unread");
            Check(SteamCommunity.ParseFavoritesPage(SampleFavoritesPage(65, 3)) is { Ids.Count: 5, Total: null }, "favourites page: the last, short page");
            Check(SteamCommunity.ParseFavoritesPage(SampleFavoritesPage(65, 1)) is { Listing: true, Last: false },
                "favourites page: a listing, not its last page (Showing 1-30 of 65)");
            Check(SteamCommunity.ParseFavoritesPage(SampleFavoritesPage(65, 3)) is { Listing: true, Last: true }
                && SteamCommunity.ParseFavoritesPage(SampleFavoritesPage(60, 2)) is { Ids.Count: 30, Last: true },
                "favourites page: the last page says so, a full one too (Showing 61-65 of 65, 31-60 of 60)");
            Check(SteamCommunity.ParseFavoritesPage(System.Text.RegularExpressions.Regex.Replace(SampleFavoritesPage(1662, 56), "Showing [^<]*", "Zeige 1.651-1.662 von 1.662 Einträgen")) is { Listing: true, Last: true }
                && SteamCommunity.ParseFavoritesPage(System.Text.RegularExpressions.Regex.Replace(SampleFavoritesPage(1662, 55), "Showing [^<]*", "Zeige 1.621-1.650 von 1.662 Einträgen")) is { Listing: true, Last: false },
                "favourites page: the paging numbers read in another language and digit grouping");
            Check(SteamCommunity.ParseFavoritesPage("<html><head><title>Sign In</title></head><body><form name=\"logon\"></form></body></html>") is { Listing: false, Last: null, Ids.Count: 0 }
                && SteamCommunity.ParseFavoritesPage("<html><body></body></html>") is { Listing: false },
                "favourites page: a login page or a blank one isn't a favourites listing");
            const ulong viewer = 76561198000000042;
            string emptyPage = $"<html><head><script>g_steamID = \"{viewer}\";</script></head><body>"
                + $"<a href=\"https://steamcommunity.com/profiles/{viewer}/myworkshopfiles/?appid=431960&browsefilter=myfavorites\">Favorites</a>"
                + "<div class=\"no_items\">No items</div></body></html>";
            Check(SteamCommunity.ParseFavoritesPage(emptyPage, viewer) is { Empty: true, Listing: false, Ids.Count: 0 }
                && SteamCommunity.ParseFavoritesPage(emptyPage.Replace($"\"{viewer}\";", "false;"), viewer) is { Empty: false }
                && SteamCommunity.ParseFavoritesPage(emptyPage, viewer + 1) is { Empty: false }
                && SteamCommunity.ParseFavoritesPage(emptyPage.Replace("myfavorites", "myfiles"), viewer) is { Empty: false }
                && SteamCommunity.ParseFavoritesPage("<html><body></body></html>", viewer) is { Empty: false }
                && SteamCommunity.ParseFavoritesPage(SampleFavoritesPage(65, 1).Replace("<body>", $"<body><script>g_steamID = \"{viewer}\";</script>"), viewer) is { Empty: false, Listing: true },
                "favourites page: the account's own empty list is Empty, never a signed-out, another account's, another tab's, a blank or a listing page");
        }
        finally { Environment.SetEnvironmentVariable("LIASCAPE_STEAM_CM_FIXTURE", was); }
    }

    // Steam's favourites page markup (the parts read): each item's filedetails link twice (picture + title), the paging text
    private static string SampleFavoritesPage(int total, int page)
    {
        int from = (page - 1) * 30, to = Math.Min(total, from + 30);
        var sb = new StringBuilder("<html><body>");
        sb.Append($"<div class=\"workshopBrowsePagingInfo\">Showing {from + 1}-{to} of {total:N0} entries</div>");
        for (int i = from; i < to; i++)
            sb.Append($"<div class=\"workshopItem\"><a href=\"https://steamcommunity.com/sharedfiles/filedetails/?id={3_100_000_000 + i}&searchtext=\"><img></a>"
                + $"<a href=\"https://steamcommunity.com/sharedfiles/filedetails/?id={3_100_000_000 + i}&searchtext=\">t</a></div>");
        return sb.Append("</body></html>").ToString();
    }

    // A hermetic stack's Browse: the Workshop's pages from the fixture's "@query" (Steam's matching done roughly: search,
    // tag groups, page), and with LIASCAPE_TEST_NO_NETWORK=1 every real connection refused before it is made — the shared
    // HTTP connect (loopback still connects: the tests' fake servers) and Steam's client protocol (no fixture → null, no
    // session). Guard for the UI matrix's hermetic Browse (probe-steam browse:fixture).
    private static async Task NoNetwork()
    {
        string? fx = Environment.GetEnvironmentVariable("LIASCAPE_STEAM_CM_FIXTURE"), nn = Environment.GetEnvironmentVariable("LIASCAPE_TEST_NO_NETWORK");
        string file = Path.Combine(Environment.GetEnvironmentVariable("HOME")!, "steam-cm-query.json");
        File.WriteAllText(file, """
            {"@query": [{"publishedfileid": "1001", "title": "Query One", "tags": ["Video", "Everyone", "Nature"]},
                        {"publishedfileid": "1002", "title": "Query Two", "tags": ["Video", "Mature", "Anime"]},
                        {"publishedfileid": "1003", "title": "Query Scene", "tags": ["Scene", "Everyone", "Anime"]},
                        {"publishedfileid": "2001", "title": "Preset One", "tags": ["Preset", "Scene", "Everyone"], "children": ["1003"]},
                        {"publishedfileid": "2002", "title": "Preset Two", "tags": ["Preset", "Scene", "Anime"], "children": ["1003"]},
                        {"publishedfileid": "2003", "title": "Preset Video", "tags": ["Preset", "Video"], "children": ["1001"]},
                        {"publishedfileid": "2004", "title": "Preset Web", "tags": ["Preset", "Web"], "children": ["1003"]}],
             "2001": {"tags": ["Preset", "Scene"], "title": "Preset One", "children": ["1003"]},
             "1003": {"tags": ["Scene"], "title": "Query Scene"}}
            """);
        var t = TimeSpan.FromSeconds(5);
        async Task<string> Q(WorkshopFilter f, bool scenes, string? q, int page) =>
            await SteamWorkshopDetails.QueryAsync(f, WorkshopTags.Build(f, scenes), q, page, 100, t) is { } r ? string.Join(",", r.Select((d) => d.Id)) : "null";
        try
        {
            Environment.SetEnvironmentVariable("LIASCAPE_TEST_NO_NETWORK", "1");
            Environment.SetEnvironmentVariable("LIASCAPE_STEAM_CM_FIXTURE", file);
            var all = new WorkshopFilter();
            Check(await Q(all, true, null, 1) == "1001,1002,1003", $"fixture query: the whole list in order ({await Q(all, true, null, 1)})");
            Check(await Q(all, false, null, 1) == "1001,1002", $"fixture query: scenes off drops the scene ({await Q(all, false, null, 1)})");
            Check(await Q(all, true, "two", 1) == "1002", $"fixture query: a search matches titles ({await Q(all, true, "two", 1)})");
            var anime = new WorkshopFilter { Include = ["Anime"] };
            Check(await Q(anime, true, null, 1) == "1002,1003", $"fixture query: an included tag ({await Q(anime, true, null, 1)})");
            Check(await Q(all, true, null, 2) == "", $"fixture query: page 2 is empty ({await Q(all, true, null, 2)})");

            // Presets: their own Type option, only with scenes + allowPresets; a preset carries Preset AND its base's type
            // tag, so an unticked Preset is excluded outright and a web-based preset stays out with Web
            async Task<string> QP(WorkshopFilter f, bool scenes, bool presets) =>
                await SteamWorkshopDetails.QueryAsync(f, WorkshopTags.Build(f, scenes, presets), null, 1, 100, t) is { } r ? string.Join(",", r.Select((d) => d.Id)) : "null";
            var plan0 = WorkshopTags.Build(all, true, true);
            Check(plan0.TagGroups.Any((g) => g.Order().SequenceEqual(new[] { "Scene", "Video" }))
                && new[] { "Web", "Application", "Preset" }.All(plan0.Excluded.Contains), $"presets: unticked → type Video + Scene, Preset excluded ({WorkshopTags.Describe(plan0)})");
            Check(await QP(all, true, true) == "1001,1002,1003", $"presets: the default list has none ({await QP(all, true, true)})");
            var incPreset = new WorkshopFilter { Include = ["Preset"] };
            Check(await QP(incPreset, true, true) == "2001,2002,2003", $"presets: Preset ticked → every preset but the web-based one ({await QP(incPreset, true, true)})");
            var incScenePreset = new WorkshopFilter { Include = ["Scene", "Preset"] };
            Check(await QP(incScenePreset, true, true) == "1003,2001,2002,2003", $"presets: Scene + Preset ticked ({await QP(incScenePreset, true, true)})");
            Check(await QP(new WorkshopFilter { Include = ["Scene"] }, true, true) == "1003", "presets: Scene alone ticked keeps presets out");
            Check(WorkshopTags.Build(incPreset, true, false).Empty, "presets: Preset ticked without presets allowed → nothing can match");
            Check(WorkshopTags.Build(incPreset, false, true).Empty, "presets: Preset ticked with scenes off → nothing can match");
            Check(WorkshopTags.Unplayable.SequenceEqual(new[] { "Web", "Application" }), $"presets: Unplayable = Web, Application ({string.Join(",", WorkshopTags.Unplayable)})");
            async Task<string> Kids(ulong parent, WorkshopFilter? f, string sort = "lastupdated") =>
                await SteamWorkshopDetails.QueryChildrenAsync(parent, WorkshopTags.ForPresets(f), sort, 1, 100, t) is { } r ? string.Join(",", r.Select((d) => d.Id)) : "null";
            Check(await Kids(1003, null) == "2001,2002", $"presets of a scene: exactly the presets naming it, the web-based one left out ({await Kids(1003, null)})");
            Check(await Kids(1002, null) == "", $"presets of a scene with none: empty ({await Kids(1002, null)})");
            Check(await Kids(1003, new WorkshopFilter { Include = ["Anime", "Video"] }, "toprated") == "2002",
                $"presets of a scene: the filter's other groups apply, its type doesn't ({await Kids(1003, new WorkshopFilter { Include = ["Anime", "Video"] }, "toprated")})");
            var kidsDetail = (await SteamWorkshopDetails.QueryChildrenAsync(1003, WorkshopTags.ForPresets(null), "lastupdated", 1, 100, t))?.FirstOrDefault();
            Check(kidsDetail?.Children.SequenceEqual(new ulong[] { 1003 }) == true, "presets of a scene: each result names its children");
            var det = await SteamWorkshopDetails.GetDetailsAsync([2001]);
            Check(det != null && det.TryGetValue(2001, out var d2001) && d2001.Title == "Preset One" && d2001.Children?.SequenceEqual(new ulong[] { 1003 }) == true,
                $"presets: GetDetails carries the title and the children ({(det != null && det.TryGetValue(2001, out var dd) ? $"{dd.Title} [{string.Join(",", dd.Children ?? [])}]" : "none")})");
            var pd = new Dictionary<string, SteamWorkshopScraper.PublishedFileDetail>
            {
                ["2001"] = new() { Id = "2001", Title = "p", Tags = ["Preset", "Scene"] },
                ["2004"] = new() { Id = "2004", Title = "w", Tags = ["Preset", "Web"] },
                ["1003"] = new() { Id = "1003", Title = "s", Tags = ["Scene"] },
            };
            string Ids(List<WallpaperResult> rs) => string.Join(",", rs.Select((x) => x.WorkshopId + (x.IsPreset ? "p" : "") + (x.IsScene ? "s" : "")));
            Check(Ids(SteamWorkshopScraper.MapToResults(["2001", "2004", "1003"], pd, true)) == "1003s", "presets: mapped results drop a preset without allowPresets");
            Check(Ids(SteamWorkshopScraper.MapToResults(["2001", "2004", "1003"], pd, true, true)) == "2001ps,1003s",
                $"presets: with allowPresets a preset is IsPreset + IsScene, a web-based one still dropped ({Ids(SteamWorkshopScraper.MapToResults(["2001", "2004", "1003"], pd, true, true))})");
            Check(Ids(SteamWorkshopScraper.MapToResults(["2001", "1003"], pd, false, true)) == "", "presets: scenes off drops presets too");
            await UserFileCalls(Path.GetDirectoryName(file)!, t);
            Environment.SetEnvironmentVariable("LIASCAPE_STEAM_CM_FIXTURE", Path.Combine(Path.GetDirectoryName(file)!, "no-such-fixture.json"));
            Check(await Q(all, true, null, 1) == "null", "fixture query: no fixture file = Steam unreachable (the fallback's cue)");
            // no fixture at all: the client protocol's session is refused before it connects
            Environment.SetEnvironmentVariable("LIASCAPE_STEAM_CM_FIXTURE", null);
            var sw = System.Diagnostics.Stopwatch.StartNew();
            var q = await Q(all, true, null, 1);
            Check(q == "null" && sw.ElapsedMilliseconds < 2000, $"no network: Steam's client protocol refused at once ({q}, {sw.ElapsedMilliseconds} ms)");
            using var http = new System.Net.Http.HttpClient(new System.Net.Http.SocketsHttpHandler { ConnectCallback = TestNetwork.ConnectCallback });
            string Err(Exception? e) => e == null ? "connected" : e.ToString();
            Exception? real = null, loop = null;
            try { await http.GetAsync("https://steamcommunity.com/"); } catch (Exception e) { real = e; }
            try { await http.GetAsync("http://127.0.0.1:1/"); } catch (Exception e) { loop = e; }
            Check(real is System.Net.Http.HttpRequestException && real.Message.Contains("LIASCAPE_TEST_NO_NETWORK"), $"no network: a real host is refused ({Err(real)})");
            Check(loop != null && !Err(loop).Contains("LIASCAPE_TEST_NO_NETWORK"), $"no network: loopback still connects (refused by the port, not the guard: {Err(loop)})");
        }
        finally
        {
            Environment.SetEnvironmentVariable("LIASCAPE_STEAM_CM_FIXTURE", fx);
            Environment.SetEnvironmentVariable("LIASCAPE_TEST_NO_NETWORK", nn);
            File.Delete(file);
        }
    }

    // "Use the Steam app"'s held child (Helpers/SteamClientHold.cs): the tail's tick can land while something holds the
    // Steam client's turn without ending in Done (an unsubscribe whose claim came back empty); the release must still come.
    // A `cat` stands in for the child: it exits once its stdin closes, as the real one releases Steam.
    private static async Task HoldTickWhileTurnHeld()
    {
        System.Diagnostics.Process? cat = null;
        var every = SteamClientHold.HeartbeatEvery;
        try
        {
            cat = System.Diagnostics.Process.Start(new System.Diagnostics.ProcessStartInfo("cat")
                { UseShellExecute = false, RedirectStandardInput = true, RedirectStandardOutput = true });
            if (cat == null) { Check(false, "steam-app hold: can't start the stand-in child (cat)"); return; }
            int pid = cat.Id;
            static bool Exited(int pid) { try { using var p = System.Diagnostics.Process.GetProcessById(pid); return p.HasExited; } catch { return true; } }
            SteamClientHold.HeartbeatEvery = TimeSpan.FromMilliseconds(70); // a 210 ms tail
            SteamClientHold.AdoptForTest(cat); // idle, its operation just over, no window beating
            await SteamClientUgc.Turn.WaitAsync();
            bool heldMeanwhile;
            try
            {
                SteamClientHold.Beat(); // a tick now, and the tail's end, both find the turn taken
                await Task.Delay(700);
                heldMeanwhile = SteamClientHold.Connected;
            }
            finally { SteamClientUgc.Turn.Release(); } // no Done: nothing else will look again
            bool gone = false;
            for (int i = 0; i < 60 && !gone; i++) { await Task.Delay(50); gone = !SteamClientHold.Connected && Exited(pid); }
            Check(heldMeanwhile && gone, $"steam-app hold: a tick while the turn is held looks again; released once it is free (held meanwhile {heldMeanwhile}, released {gone})");
        }
        finally
        {
            SteamClientHold.HeartbeatEvery = every;
            try { if (cat is { HasExited: false }) cat.Kill(); } catch { }
            cat?.Dispose();
        }
    }

    private static async Task RunAll()
    {
        Check(SecretStore.Backend == ExpectBackend, $"secrets: the {ExpectBackend} backend is in use ({SecretStore.Backend})");
        ActionRule();
        OneOffRoutes();
        ReconcileSkipsBlocked();
        WarmUp();
        await LoggedOffSessionLetsGo();
        await LeftCallerKeepsConnect();
        await HoldTickWhileTurnHeld();
        FavouritesMerge();
        await NoNetwork();
        SteamOps.SignOut();
        SecretStore.Set(SecretStore.RefreshToken, FakeJwt(76561190000000009));
        SettingsService.Update(s => { s.SteamId = 76561190000000009; s.SteamAccountName = "old"; s.SteamSignInRejected = true; });

        // validation: nothing reaches the sign-in
        Check(SteamOps.StartPasswordLogin("someone", "") is { Length: > 0 }, "an empty password is refused before Steam");
        Check(SteamOps.StartPasswordLogin("  ", Password) is { Length: > 0 }, "an empty account name is refused before Steam");
        Check(_driverCalls == 0, "…and the sign-in never ran");
        Check(await SteamOps.SubmitLoginCode("ABCDE") is { Length: > 0 }, "a code with no sign-in waiting → an error (409)");

        // email code: a wrong one → asked again (retry), the right one → signed in, saved like the QR path
        SteamOps.LoginDriver = Script("email");
        Check(SteamOps.StartPasswordLogin("tester", Password) == null, "email: started");
        var (t, p) = await NextEvent("steam-login-code");
        Check(Str(p, "kind") == "email" && Str(p, "hint") == "example.com" && !Bool(p, "retry"), $"email: steam-login-code {{kind: email, hint: example.com}} ({p})");
        Check(_passwordSeen == Password, "email: the sign-in got the password");
        Check(await SteamOps.SubmitLoginCode("wrong") == null, "email: a wrong code is handed on");
        (t, p) = await NextEvent("steam-login-code");
        Check(Str(p, "kind") == "email" && Bool(p, "retry"), "email: a wrong code → asked again with retry");
        Check(await SteamOps.SubmitLoginCode(" ab cde ") == null, "email: the right code (spaces / case forgiven) is handed on");
        (t, p) = await NextEvent("steam-signed-in");
        var s = SettingsService.Load();
        Check(Bool(p, "signedIn") && Str(p, "accountName") == "tester-acct" && !Bool(p, "rejected"), $"email: steam-signed-in with the account ({p})");
        Check(SecretStore.Get(SecretStore.RefreshToken) == FakeJwt(76561190000000001) && s.SteamId == 76561190000000001 && s.SteamAccountName == "tester-acct",
            "email: the refresh token, Steam ID and account name are saved");
        Check(!s.SteamSignInRejected && SecretStore.Get(SecretStore.AccessToken) == null, "email: a new sign-in clears SteamSignInRejected and the old cookie");
        SignedInSecretChecks(FakeJwt(76561190000000001), "email");

        // device (authenticator) code
        SteamOps.LoginDriver = Script("device", "F00D5");
        Check(SteamOps.StartPasswordLogin("tester2", Password) == null, "device: started");
        (t, p) = await NextEvent("steam-login-code");
        Check(Str(p, "kind") == "device" && Str(p, "hint") == "", $"device: steam-login-code {{kind: device}} ({p})");
        await SteamOps.SubmitLoginCode("f00d5");
        (t, p) = await NextEvent("steam-signed-in");
        Check(Str(p, "accountName") == "tester2-acct", "device: signed in");

        // approve in the app — or type the app's code: a wrong one → retry, the right one → signed in
        SteamOps.LoginDriver = Script("confirm", "C0DE1");
        Check(SteamOps.StartPasswordLogin("tester3", Password) == null, "confirm: started");
        (t, p) = await NextEvent("steam-login-code");
        Check(Str(p, "kind") == "confirm", $"confirm: steam-login-code {{kind: confirm}} ({p})");
        await SteamOps.SubmitLoginCode("nope1");
        (t, p) = await NextEvent("steam-login-code");
        Check(Str(p, "kind") == "confirm" && Bool(p, "retry"), "confirm: a wrong app code → retry");
        await SteamOps.SubmitLoginCode("C0DE1");
        (t, p) = await NextEvent("steam-signed-in");
        Check(Str(p, "accountName") == "tester3-acct", "confirm: signed in via the app's code");

        // cancel while Steam waits for a code: nothing saved
        var before = SettingsService.Load().SteamAccountName;
        SteamOps.LoginDriver = Script("email");
        SteamOps.StartPasswordLogin("tester4", Password);
        await NextEvent("steam-login-code");
        SteamOps.CancelPasswordLogin();
        await NextEvent("steam-login-cancelled");
        Check(SettingsService.Load().SteamAccountName == before, "cancel: steam-login-cancelled, the saved sign-in unchanged");
        Check(await SteamOps.SubmitLoginCode("ABCDE") is { Length: > 0 }, "cancel: a late code → an error (nothing waiting)");

        // a second Sign in replaces a running one (the first is dropped quietly)
        SteamOps.LoginDriver = Script("hang");
        SteamOps.StartPasswordLogin("tester5", Password);
        SteamOps.LoginDriver = Script("device", "AAAAA");
        SteamOps.StartPasswordLogin("tester6", Password);
        (t, p) = await NextEvent("steam-login-code");
        Check(Str(p, "kind") == "device", "replace: the new sign-in's step arrives, the old one is dropped without an error event");
        SteamOps.CancelPasswordLogin();
        await NextEvent("steam-login-cancelled");

        // timeout
        SteamOps.LoginTimeout = TimeSpan.FromMilliseconds(600);
        SteamOps.LoginDriver = Script("email");
        SteamOps.StartPasswordLogin("tester7", Password);
        await NextEvent("steam-login-code");
        (t, p) = await NextEvent("steam-login-error", 3000);
        Check(Str(p, "message").Contains("timed out"), $"timeout: steam-login-error \"timed out\" ({Str(p, "message")})");
        SteamOps.LoginTimeout = TimeSpan.FromSeconds(20);

        // wrong password: Steam's answer in words, no retry
        int calls = _driverCalls;
        SteamOps.LoginDriver = Script("x", fail: new SteamLoginException(SteamAuthService.LoginMessage(EResult.InvalidPassword), EResult.InvalidPassword));
        SteamOps.StartPasswordLogin("tester8", Password);
        (t, p) = await NextEvent("steam-login-error");
        Check(Str(p, "message") == "Wrong account name or password." && !Bool(p, "rateLimited"), $"wrong password: \"{Str(p, "message")}\"");
        await Task.Delay(300);
        Check(_driverCalls == calls + 1, "wrong password: tried once, never again on its own");

        // rate limit: said as such, and new attempts are refused for a while (no driver call)
        SteamOps.LoginDriver = Script("x", fail: new SteamLoginException(SteamAuthService.LoginMessage(EResult.RateLimitExceeded), EResult.RateLimitExceeded));
        SteamOps.StartPasswordLogin("tester9", Password);
        (t, p) = await NextEvent("steam-login-error");
        Check(Bool(p, "rateLimited") && Str(p, "message").Contains("limiting"), $"rate limit: rateLimited + \"{Str(p, "message")}\"");
        calls = _driverCalls;
        var held = SteamOps.StartPasswordLogin("tester9", Password);
        Check(held is { } h && h.Contains("limiting") && _driverCalls == calls, $"rate limit: the next attempt is refused before Steam ({held})");

        await DrainTests();
        await SecretTests();
    }

    // ---- where the secrets live (Helpers/SecretStore.cs) ----

    // the backend this run must use: LIASCAPE_TEST_EXPECT_SECRETS=keyring under a private Secret Service, else the file fallback
    private static string ExpectBackend => Environment.GetEnvironmentVariable("LIASCAPE_TEST_EXPECT_SECRETS") is "keyring" ? "keyring" : "file";
    private static string SettingsFile => SettingsService.FilePath;
    private static string Text(string f) => File.Exists(f) ? File.ReadAllText(f) : "";
    private static readonly List<string> SecretValues = [];

    // after a sign-in: settings.json has no token; the file fallback holds it 0600 (file) / doesn't (keyring)
    private static void SignedInSecretChecks(string token, string label)
    {
        SecretValues.Add(token);
        var st = Text(SettingsFile);
        Check(st.Length > 0 && !st.Contains(token) && !st.Contains("SteamRefreshToken"), $"{label}: settings.json holds no token (nor the key)");
        if (SecretStore.Backend == "file")
        {
            var f = SecretStore.FallbackPath;
            Check(File.Exists(f) && Text(f).Contains(token), $"{label}: the token is in the file fallback");
#pragma warning disable CA1416
            Check(File.Exists(f) && File.GetUnixFileMode(f) == (UnixFileMode.UserRead | UnixFileMode.UserWrite), $"{label}: the file fallback is 0600");
#pragma warning restore CA1416
        }
        else Check(!Text(SecretStore.FallbackPath).Contains(token), $"{label}: the token is in the keyring, not the file fallback");
    }

    private static async Task SecretTests()
    {
        string home = Environment.GetEnvironmentVariable("HOME")!;
        const string Rt = "FAKE-RT-eyJzdWIiOiI3NjU2MTE5MDAwMDAwMDAwMSJ9", At = "FAKE-AT-76561190000000001%7C%7Cabc", Ls = "FAKE-LS-pasted-cookie";
        SecretValues.AddRange([Rt, At, Ls]);
        bool NoneIn(string text) => !text.Contains(Rt) && !text.Contains(At) && !text.Contains(Ls);

        // stored: the three secrets live in the store, never in settings.json or GET /settings
        SteamOps.SignOut();
        SettingsService.Update(x => { x.SteamId = 76561190000000001; x.SteamAccountName = "stored"; });
        SecretStore.Set(SecretStore.RefreshToken, Rt); SecretStore.Set(SecretStore.AccessToken, At); SecretStore.Set(SecretStore.LoginSecure, Ls);
        Check(SecretStore.Get(SecretStore.RefreshToken) == Rt && SecretStore.Get(SecretStore.AccessToken) == At && SecretStore.Get(SecretStore.LoginSecure) == Ls,
            "stored: the three secrets read back from the store");
        Check(NoneIn(Text(SettingsFile)), "stored: settings.json holds none of them");
        Check(SteamAuthService.HasRefreshToken() && SteamOps.Status().ToString()!.Contains("signedIn = True"), "stored: /steam/status says signed in");
        if (ExpectBackend == "file")
            Check(Text(SecretStore.FallbackPath).Contains(Rt), "stored: …in the file fallback");
        var api = System.Text.Json.JsonSerializer.Serialize(SettingsService.Load());
        Check(NoneIn(api), "GET /settings carries none of them");

        // sign-out removes them from the store (the cache too: a fresh process view)
        SteamOps.SignOut();
        SecretStore.ResetForTest();
        Check(SecretStore.Get(SecretStore.RefreshToken) == null && SecretStore.Get(SecretStore.AccessToken) == null && SecretStore.Get(SecretStore.LoginSecure) == null,
            "sign-out: every secret is gone from the store");
        Check(NoneIn(Text(SecretStore.FallbackPath)) && NoneIn(Text(SettingsFile)), "sign-out: none left in the file fallback or settings.json");
        Check(!SteamAuthService.HasUsableSignIn(SettingsService.Load()), "sign-out: no usable sign-in");

        StubKeyringTests(home);
        SecretStore.ResetForTest();
    }

    // The Secret Service path against a STUB secret-tool (records argv + emulates store/lookup/clear in files): the value goes
    // over stdin, never argv; a lookup the keyring refuses reads as signed out and isn't repeated. Never a real keyring.
    private static void StubKeyringTests(string home)
    {
        string dir = Path.Combine(home, "stub-keyring"), tool = Path.Combine(home, "stub-bin", "secret-tool"), argv = Path.Combine(home, "secret-tool.argv");
        Directory.CreateDirectory(dir); Directory.CreateDirectory(Path.GetDirectoryName(tool)!);
        File.WriteAllText(tool, $$"""
            #!/bin/sh
            printf '%s\n' "$*" >> '{{argv}}'
            op=$1; name=; prev=
            for a in "$@"; do [ "$prev" = name ] && name=$a; prev=$a; done
            [ -f '{{dir}}/deny' ] && [ "$op" = lookup ] && { echo "secret-tool: Cannot unlock the collection" >&2; exit 1; }
            case $op in
              store) cat > '{{dir}}'/"$name" ;;
              lookup) [ -f '{{dir}}'/"$name" ] || exit 1; cat '{{dir}}'/"$name" ;;
              clear) rm -f '{{dir}}'/"$name" ;;
            esac
            """);
#pragma warning disable CA1416
        File.SetUnixFileMode(tool, UnixFileMode.UserRead | UnixFileMode.UserWrite | UnixFileMode.UserExecute);
#pragma warning restore CA1416
        string bus = Path.Combine(home, "stub-bus");
        File.WriteAllText(bus, "");
        string? oldBus = Environment.GetEnvironmentVariable("DBUS_SESSION_BUS_ADDRESS");
        Environment.SetEnvironmentVariable("DBUS_SESSION_BUS_ADDRESS", "unix:path=" + bus);
        Environment.SetEnvironmentVariable("LIASCAPE_SECRET_TOOL", tool);
        try
        {
            SecretStore.ResetForTest();
            string token = FakeJwt(76561190000000002);
            SecretValues.Add(token);
            SteamAuthService.SaveSignIn(token, 76561190000000002, "stub-acct");
            Check(SecretStore.Backend == "keyring", "stub keyring: secret-tool + a session bus → the Secret Service backend");
            SecretStore.ResetForTest();
            Check(SecretStore.Get(SecretStore.RefreshToken) == token, "stub keyring: the token stored and looked up through secret-tool");
            Check(Text(Path.Combine(dir, SecretStore.RefreshToken)) == token, "stub keyring: secret-tool got the exact value on stdin");
            Check(!Text(argv).Contains(token) && Text(argv).Contains("store --label=") && Text(argv).Contains("application liascape name steam-refresh-token"),
                "stub keyring: the value never on secret-tool's command line");
            Check(!Text(SecretStore.FallbackPath).Contains(token) && !Text(SettingsFile).Contains(token), "stub keyring: not in the file fallback or settings.json");
            // a leftover in the file fallback (a time without a keyring) moves into the keyring when read
            Environment.SetEnvironmentVariable("LIASCAPE_SECRETS", "file");
            SecretStore.ResetForTest();
            SecretStore.Set(SecretStore.LoginSecure, "FAKE-LS-leftover");
            SecretValues.Add("FAKE-LS-leftover");
            Environment.SetEnvironmentVariable("LIASCAPE_SECRETS", null);
            SecretStore.ResetForTest();
            Check(SecretStore.Get(SecretStore.LoginSecure) == "FAKE-LS-leftover" && Text(Path.Combine(dir, SecretStore.LoginSecure)) == "FAKE-LS-leftover"
                && !Text(SecretStore.FallbackPath).Contains("FAKE-LS-leftover"), "stub keyring: a file-fallback leftover moves into the keyring");
            // denied (a locked keyring whose prompt was dismissed): signed out, no crash, not asked again right away
            SecretStore.Set(SecretStore.RefreshToken, token);
            SecretStore.ResetForTest();
            Check(SecretStore.Backend == "keyring", "stub keyring: (detected before the keyring starts refusing)");
            File.WriteAllText(Path.Combine(dir, "deny"), "");
            Check(SecretStore.Get(SecretStore.RefreshToken) == null, "stub keyring: a refused lookup (stored token, locked keyring) reads as signed out, no crash");
            int calls = File.ReadAllLines(argv).Length;
            SecretStore.Get(SecretStore.RefreshToken); SecretStore.Get(SecretStore.AccessToken);
            Check(File.ReadAllLines(argv).Length == calls, "stub keyring: …and the keyring isn't asked again (no prompt loop)");
            File.Delete(Path.Combine(dir, "deny"));
            SecretStore.ResetForTest();
            SteamOps.SignOut();
            Check(!File.Exists(Path.Combine(dir, SecretStore.RefreshToken)) && !File.Exists(Path.Combine(dir, SecretStore.LoginSecure)),
                "stub keyring: sign-out clears them from the keyring");
        }
        finally
        {
            Environment.SetEnvironmentVariable("DBUS_SESSION_BUS_ADDRESS", oldBus);
            Environment.SetEnvironmentVariable("LIASCAPE_SECRET_TOOL", null);
        }
    }

    // Unsubscribes without a usable sign-in: the fallback order's last step, each item's page through the Steam to-do, one at a
    // time (stub xdg-open records the URL); one still in its Undo window stays queued through a sign-out.
    private static async Task DrainTests()
    {
        string home = Environment.GetEnvironmentVariable("HOME")!;
        string bin = Path.Combine(home, "selftest-bin"), rec = Path.Combine(home, "xdg-open.urls");
        Directory.CreateDirectory(bin);
        File.WriteAllText(Path.Combine(bin, "xdg-open"), $"#!/bin/sh\nprintf '%s\\n' \"$1\" >> '{rec}'\n");
        File.SetUnixFileMode(Path.Combine(bin, "xdg-open"), UnixFileMode.UserRead | UnixFileMode.UserWrite | UnixFileMode.UserExecute);
        Environment.SetEnvironmentVariable("PATH", bin + ":" + Environment.GetEnvironmentVariable("PATH"));
        string steamWs = Path.Combine(home, ".local/share/Steam/steamapps/workshop/content/431960");
        foreach (var id in new[] { "800000001", "800000002", "800000003", "800000004" }) Directory.CreateDirectory(Path.Combine(steamWs, id));
        async Task<List<string>> Urls(int n)
        {
            for (int i = 0; i < 100 && (File.Exists(rec) ? File.ReadAllLines(rec).Length : 0) < n; i++) await Task.Delay(30);
            return File.Exists(rec) ? [.. File.ReadAllLines(rec)] : [];
        }

        // the latest WS steam-todo payload (the Steam to-do — Web/SteamTodo.cs; other events are dropped here)
        JsonElement? Todo()
        {
            JsonElement? last = null;
            while (Events.TryDequeue(out var e))
                if (e.Type == "steam-todo") { using var d = JsonDocument.Parse(e.Json); last = d.RootElement.GetProperty("payload").Clone(); }
            return last;
        }
        string Show(JsonElement? p) => p?.GetRawText() ?? "none";
        int I(JsonElement? p, string k) => p is { } v && v.TryGetProperty(k, out var x) && x.ValueKind == JsonValueKind.Number ? x.GetInt32() : -1;
        string CurId(JsonElement? p) => p is { } v && v.TryGetProperty("current", out var c) ? c.GetProperty("id").GetString() ?? "" : "";
        bool Pending(string id) => WorkshopUnsubQueue.SnapshotPending().Contains(id);
        bool Blocked(string id) => WorkshopUnsubQueue.SnapshotBlockedSet().Contains(id);
        Todo();

        // a Withdraw whose save fails (a full disk): the id still waits in the file, but no drain may send it, and the next
        // save that works drops it there too (AppOps.DeleteFromSource answers such an item as kept)
        {
            const string W = "800000077";
            string unsubFile = Path.Combine(AppDirs.Config, "workshop_unsub.json");
            WorkshopUnsubQueue.AddPending([W]);
            Environment.SetEnvironmentVariable("LIASCAPE_TEST_UNSUB_SAVE_FAIL", "1");
            try { WorkshopUnsubQueue.Withdraw([W]); }
            finally { Environment.SetEnvironmentVariable("LIASCAPE_TEST_UNSUB_SAVE_FAIL", null); }
            Check(File.ReadAllText(unsubFile).Contains(W), "a Withdraw whose save fails: its id still in the file (else this proved nothing)");
            var claimed = WorkshopUnsubQueue.Claim([W], dueOnly: false);
            WorkshopUnsubQueue.Release(claimed);
            Check(!WorkshopUnsubQueue.SnapshotDue().Contains(W) && claimed.Count == 0 && !Pending(W),
                $"…no drain finds it pending or claims it (claimed: {string.Join(" ", claimed)})");
            WorkshopUnsubQueue.Block("800000078"); // the next write that works
            Check(!File.ReadAllText(unsubFile).Contains(W), "…the next save that works drops it from the file");
            WorkshopUnsubQueue.DropBlock("800000078");
        }

        await UnsubKeptThroughSignOut(Urls, Pending);
        File.Delete(rec); // the checks below count pages from here

        // "Subscribe with Steam login", signed out: the drain's last step, the item's page opens
        SteamOps.SignOut();
        SettingsService.Update(x => x.WorkshopDownloadMode = "subscribe");
        WorkshopUnsubQueue.AddPending(["800000001"]);
        var r = await WorkshopDownloader.DrainUnsubQueueAsync(SettingsService.Load(), null, CancellationToken.None);
        var urls = await Urls(1);
        Check(urls.LastOrDefault() == "steam://url/CommunityFilePage/800000001", $"unsub, signed out: its page opens in Steam ({string.Join(" ", urls)})");
        Check(r.OpenedInSteam == 1 && (r.Message ?? "") == "Click Unsubscribe on the page Steam opened, then Next.", $"…the message says what to click ({r.Message})");
        var tp = Todo();
        Check(Str(tp ?? default, "action") == "unsubscribe" && I(tp, "index") == 1 && I(tp, "total") == 1 && CurId(tp) == "800000001",
            $"…WS steam-todo: unsubscribe 1 of 1, the item ({Show(tp)})");
        Check(Pending("800000001"), "…still pending while its page waits (blocked only on Next)");
        SteamTodo.Next();
        tp = Todo();
        Check(!Pending("800000001") && Blocked("800000001") && tp is { } f1 && f1.TryGetProperty("finished", out _), $"Next: pending → blocked, the to-do finished ({Show(tp)})");

        // three Steam has (+1 it hasn't — an owned one-off copy, never a subscription: no page, blocked at once), under a
        // sign-in Steam turned down: one page at a time, Next / Open again / Skip / Stop
        SecretStore.Set(SecretStore.RefreshToken, FakeJwt(76561190000000001));
        SettingsService.Update(x => { x.SteamId = 76561190000000001; x.SteamSignInRejected = true; });
        WorkshopUnsubQueue.AddPending(["800000002", "800000099", "800000003", "800000004"]);
        r = await WorkshopDownloader.DrainUnsubQueueAsync(SettingsService.Load(), null, CancellationToken.None);
        urls = await Urls(2);
        await Task.Delay(200);
        urls = await Urls(0);
        Check(urls.Count == 2 && urls[^1] == "steam://url/CommunityFilePage/800000002",
            $"unsub, sign-in rejected, 3 items Steam has: only the first page opens — never the subscriptions list ({string.Join(" ", urls)})");
        Check(r.OpenedInSteam == 3 && (r.Message ?? "").StartsWith("Steam opens the 3 wallpapers one at a time"), $"…3 in the to-do, the message says what to click ({r.Message})");
        Check(!Pending("800000099") && Blocked("800000099"), "…the one Steam doesn't have (no Steam folder): no entry, no page, blocked at once");
        tp = Todo();
        Check(I(tp, "index") == 1 && I(tp, "total") == 3 && I(tp, "remaining") == 3, $"…WS steam-todo: 1 of 3 ({Show(tp)})");
        await Task.Delay(300);
        Check((await Urls(0)).Count == 2, "…nothing else opens by itself");
        var again = await WorkshopDownloader.DrainUnsubQueueAsync(SettingsService.Load(), null, CancellationToken.None);
        Check(again.OpenedInSteam == 0 && (await Urls(0)).Count == 2, "…a second drain leaves the to-do's ids alone");
        SteamTodo.Next();
        urls = await Urls(3);
        tp = Todo();
        Check(urls.Count == 3 && urls[^1] == "steam://url/CommunityFilePage/800000003" && I(tp, "index") == 2 && CurId(tp) == "800000003",
            $"Next: the second page opens, 2 of 3 ({urls.LastOrDefault()}, {Show(tp)})");
        Check(Blocked("800000002") && !Pending("800000002"), "…the first is blocked");
        SteamTodo.Reopen();
        urls = await Urls(4);
        Check(urls.Count == 4 && urls[^1] == "steam://url/CommunityFilePage/800000003", "Open again: the same page again");
        SteamTodo.Skip();
        urls = await Urls(5);
        Check(urls.Count == 5 && urls[^1] == "steam://url/CommunityFilePage/800000004", $"Skip: the third page opens ({urls.LastOrDefault()})");
        Check(!Pending("800000003") && !Blocked("800000003"), "…the skipped one stays subscribed: out of pending AND blocked");
        SteamTodo.Stop();
        tp = Todo();
        await Task.Delay(200);
        Check(!Pending("800000004") && !Blocked("800000004") && tp is { } f2 && f2.TryGetProperty("finished", out _) && (await Urls(0)).Count == 5,
            $"Stop: the rest stays subscribed, the to-do finished, nothing more opens ({Show(tp)})");

        WorkshopUnsubQueue.AddPending(["800000098"]);
        r = await WorkshopDownloader.DrainUnsubQueueAsync(SettingsService.Load(), null, CancellationToken.None);
        await Task.Delay(300);
        Check(r.OpenedInSteam == 0 && r.Message == null && (await Urls(0)).Count == 5 && Todo() == null, "unsub of an item Steam doesn't have: nothing opens, no to-do, no message");

        // "Use the Steam app" with no Steam client here (no steamclient.so in this HOME) and no usable sign-in: the page too
        SteamOps.SignOut();
        SettingsService.Update(x => x.WorkshopDownloadMode = "steamapp");
        Directory.CreateDirectory(Path.Combine(steamWs, "800000005"));
        WorkshopUnsubQueue.AddPending(["800000005"]);
        r = await WorkshopDownloader.DrainUnsubQueueAsync(SettingsService.Load(), null, CancellationToken.None);
        urls = await Urls(6);
        Check(urls.Count == 6 && urls[^1] == "steam://url/CommunityFilePage/800000005" && r.OpenedInSteam == 1 && Pending("800000005"),
            $"unsub, Use the Steam app with no Steam client, signed out: its page opens through the to-do ({urls.LastOrDefault()}, {r.Message})");
        SteamTodo.Stop();
        Todo();

        // an id an Undo took back after the drain's snapshot (no longer pending) gets no page and no to-do entry
        SteamOps.SignOut();
        SettingsService.Update(x => x.WorkshopDownloadMode = "subscribe");
        Directory.CreateDirectory(Path.Combine(steamWs, "800000019"));
        int n19 = (await Urls(0)).Count;
        r = WorkshopDownloader.UnsubscribeInSteamApp(SettingsService.Load(), ["800000019"], "selftest: withdrawn since the snapshot");
        await Task.Delay(300);
        Check(r.OpenedInSteam == 0 && r.Message == null && (await Urls(0)).Count == n19 && !SteamTodo.QueuedUnsubscribes().Contains("800000019") && !Blocked("800000019"),
            $"unsub, an id withdrawn since the drain's snapshot: no page, no to-do entry, not blocked ({r.OpenedInSteam} opened, {r.Message})");
        SteamTodo.Stop();
        Todo();

        SteamOps.SignOut();
        await ResubscribeToPage(Urls);
        SteamOps.SignOut();
        await ResubscribeRateLimited(Urls);
        SteamOps.SignOut();
        SettingsService.Update(x => x.WorkshopDownloadMode = "subscribe");
    }

    // Undo's re-subscribe with a usable sign-in while Steam limits this connection (SteamGate's cooldown): a rate limit is never
    // a reason for the page (the order's rule) — nothing more is sent, no page opens, and the words say why
    private static async Task ResubscribeRateLimited(Func<int, Task<List<string>>> urls)
    {
        SettingsService.Update(x => { x.WorkshopDownloadMode = "subscribe"; x.SteamId = 76561190000000001; x.SteamSignInRejected = false; });
        SecretStore.Set(SecretStore.LoginSecure, "76561190000000001||selftest-cookie-not-real");
        SteamGate.Trip(TimeSpan.FromMinutes(5));
        try
        {
            foreach (var ids in new[] { new[] { "800000018" }, new[] { "800000018", "800000020" } })
            {
                int n0 = (await urls(0)).Count;
                var msg = await WorkshopDownloader.ResubscribeAsync(ids, SettingsService.Load(), CancellationToken.None);
                await Task.Delay(300);
                bool quiet = SteamTodo.QueuedSubscribes().Count == 0 && (await urls(0)).Count == n0;
                Check(quiet && msg != null && msg.StartsWith("Undone, but Steam is limiting requests from this connection")
                    && (ids.Length == 1 ? msg.Contains("it isn't subscribed again") : msg.Contains("they aren't subscribed again")),
                    $"undo's re-subscribe, rate-limited, {ids.Length} item(s): no page, no to-do entry, the status says Steam is limiting requests ({msg})");
                if (!quiet) SteamTodo.Stop();
            }
        }
        finally { SteamGate.ResetForSelfTest(); SecretStore.Delete(SecretStore.LoginSecure); }
    }

    // A Workshop item in the library (+ its Steam folder), as auto-import would have it; a plain imported one beside it
    private static LibraryItem LibItem(string key, string? workshopId)
    {
        string source = workshopId != null ? LibraryStore.Workshop : LibraryStore.Imported;
        string dir = Path.Combine(LibraryStore.SourceDir(source), key);
        Directory.CreateDirectory(dir);
        File.WriteAllBytes(Path.Combine(dir, key + ".mp4"), [0, 0, 0, 0]);
        LibraryStore.UpdateIndex(source, idx => { idx[key] = new LibMeta { Title = "selftest " + key, WorkshopId = workshopId }; return true; });
        return LibraryService.LoadAll().First(i => i.VideoPath.StartsWith(dir + "/", StringComparison.Ordinal));
    }
    private static bool InLibrary(string key) => LibraryService.LoadAll().Any(i => Path.GetFileName(Path.GetDirectoryName(i.VideoPath)) == key);

    // the latest WS unsub-progress message since the last call (other events are dropped here)
    private static async Task<string?> UnsubMessage(int ms = 1500)
    {
        string? msg = null;
        for (var until = DateTime.UtcNow.AddMilliseconds(ms); DateTime.UtcNow < until && msg == null; await Task.Delay(30))
            while (Events.TryDequeue(out var e))
                if (e.Type == "unsub-progress")
                {
                    using var d = JsonDocument.Parse(e.Json);
                    if (d.RootElement.GetProperty("payload").TryGetProperty("message", out var m) && m.ValueKind == JsonValueKind.String) msg = m.GetString();
                }
        return msg;
    }

    // An unsubscribe still inside its Undo window when the sign-in ends (signed out here, or Steam turning it down) stays queued,
    // the item still deleted: never dropped. At the window's end the drain takes the fallback order's last step, the items'
    // pages through the Steam to-do, one at a time.
    private static async Task UnsubKeptThroughSignOut(Func<int, Task<List<string>>> urls, Func<string, bool> pending)
    {
        SettingsService.Update(x => x.WorkshopDownloadMode = "subscribe");
        string steamWs = Path.Combine(Environment.GetEnvironmentVariable("HOME")!, ".local/share/Steam/steamapps/workshop/content/431960");
        void SignIn() { SecretStore.Set(SecretStore.RefreshToken, FakeJwt(76561190000000001)); SettingsService.Update(x => { x.SteamId = 76561190000000001; x.SteamSignInRejected = false; }); }
        foreach (var id in new[] { "800000011", "800000012" }) Directory.CreateDirectory(Path.Combine(steamWs, id));
        int opened0 = (await urls(0)).Count;
        await UnsubMessage(0);

        SignIn();
        var w1 = LibItem("800000011", "800000011");
        AppOps.DeleteFromSource([w1]);
        Check(!InLibrary("800000011") && pending("800000011"), "sign-out in the Undo window: (set-up) Delete from source trashed it and queued the unsubscribe");
        SteamOps.SignOut();
        await Task.Delay(300);
        Check(!InLibrary("800000011") && pending("800000011") && SteamTodo.QueuedUnsubscribes().Count == 0 && (await urls(0)).Count == opened0,
            "sign-out in the Undo window: the unsubscribe stays queued, the item stays deleted, nothing opened yet");

        // Steam turning the sign-in down inside the window (what SteamAuthService does when it can't make the cookie)
        SignIn();
        var w2 = LibItem("800000012", "800000012");
        AppOps.DeleteFromSource([w2]);
        SettingsService.Update(x => x.SteamSignInRejected = true);
        SteamOps.SignInLost();
        await Task.Delay(300);
        Check(!InLibrary("800000012") && pending("800000012") && (await urls(0)).Count == opened0,
            "sign-in rejected in the Undo window: the unsubscribe stays queued, the item stays deleted");

        // the window's end: the drain opens the first page, both in the to-do
        await Task.Delay(SteamOps.UnsubUndoWindow + TimeSpan.FromMilliseconds(600));
        var msg = await UnsubMessage(5000);
        var u = await urls(opened0 + 1);
        var queued = SteamTodo.QueuedUnsubscribes();
        Check(u.Count == opened0 + 1 && u[^1] == "steam://url/CommunityFilePage/800000011" && queued.Contains("800000011") && queued.Contains("800000012")
            && msg != null && msg.StartsWith("Steam opens the 2 wallpapers one at a time"),
            $"…the Undo window's end: the first item's page opens, both in the Steam to-do, the status says what to click ({msg}; {string.Join(" ", u.Skip(opened0))})");
        SteamTodo.Stop();
        await Task.Delay(200);
        SteamOps.SignOut();
        await UnsubMessage(0);
    }

    // Undo's re-subscribe (WorkshopDownloader.ResubscribeAsync) under "Subscribe with Steam login" without a usable sign-in
    // (signed out, or one Steam turned down): the fallback order's last step, each item's page through the Steam to-do; the
    // status bar's words say what to click
    private static async Task ResubscribeToPage(Func<int, Task<List<string>>> urls)
    {
        SettingsService.Update(x => x.WorkshopDownloadMode = "subscribe");
        foreach (var (state, setUp) in new (string, Action)[]
        {
            ("signed out", () => SteamOps.SignOut()),
            ("sign-in rejected", () => { SecretStore.Set(SecretStore.RefreshToken, FakeJwt(76561190000000001)); SettingsService.Update(x => { x.SteamId = 76561190000000001; x.SteamSignInRejected = true; }); }),
        })
        {
            setUp();
            foreach (var ids in new[] { new[] { "800000016" }, new[] { "800000016", "800000017" } })
            {
                int n0 = (await urls(0)).Count;
                var msg = await WorkshopDownloader.ResubscribeAsync(ids, SettingsService.Load(), CancellationToken.None);
                var u = await urls(n0 + 1);
                bool ok = msg != null && msg.StartsWith("Undone. To keep ")
                    && (ids.Length == 1 ? msg.Contains("click Subscribe on the page Steam opened") : msg.Contains("each of the 2 pages"))
                    && SteamTodo.QueuedSubscribes().Count == ids.Length && u.Count == n0 + 1 && u[^1] == $"steam://url/CommunityFilePage/{ids[0]}";
                Check(ok, $"undo's re-subscribe, {state}, {ids.Length} item(s): its page through the Steam to-do, the status says what to click ({msg})");
                SteamTodo.Stop();
                await Task.Delay(200);
            }
        }
        SteamOps.SignOut();
    }

    private static void ReconcileSkipsBlocked()
    {
        string we = Path.Combine(Environment.GetEnvironmentVariable("HOME")!, "reconcile-ws", "431960");
        foreach (var id in new[] { "800000021", "800000022" })
        {
            Directory.CreateDirectory(Path.Combine(we, id));
            File.WriteAllBytes(Path.Combine(we, id, "v.mp4"), [0, 0, 0, 0]);
            LibItem(id, id);
        }
        WorkshopUnsubQueue.AddPending(["800000021"]);
        WorkshopUnsubQueue.MarkBlocked("800000021");
        LibraryService.ReconcileDirectDownloads(we, copyFilesInsteadOfSymlinking: false);
        string own(string id) => Path.Combine(LibraryStore.SourceDir(LibraryStore.Workshop), id);
        string link(string id) => Path.Combine(LibraryStore.SourceDir(LibraryStore.Local), id);
        bool isLink(string p) => (File.Exists(p) || Directory.Exists(p)) && new FileInfo(p).LinkTarget != null;
        Check(Directory.Exists(own("800000021")) && !isLink(own("800000021")) && !isLink(link("800000021")),
            "reconcile: a blocked id's own workshop/<id> copy stays, no link into Steam's lingering folder");
        Check(!Directory.Exists(own("800000022")) && isLink(link("800000022")), "reconcile: an unblocked id's copy still gives way to Steam's folder");
        WorkshopUnsubQueue.Unblock("800000021");
    }
}
