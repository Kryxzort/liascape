using System;
using System.Diagnostics;
using System.IO;
using System.Linq;
using System.Net.Http;
using System.Text.Json;
using System.Threading;
using System.Threading.Tasks;
using Liascape.Models;
using Liascape.Web;

namespace Liascape.Helpers;

public static class WorkshopDownloader
{
    public static async Task<string> AcquireAsync(
        string workshopId,
        AppSettings settings,
        IProgress<(double Progress, string Status)>? progress,
        CancellationToken ct,
        string? title = null)
    {
        // the one rule (Blocked): a mode that can't download now refuses before anything reaches Steam
        if (Blocked(settings, WorkshopAction.Download) is { } blocked) throw new InvalidOperationException(blocked);
        _took.TryRemove(workshopId, out _);
        // Already present (WE/Steam downloaded it) — skip re-download.
        // Subscribe mode still subscribes below so the item is tracked online even if present.
        bool alreadyHave = false;
        foreach (var dir in ExistingWorkshopDirs(settings.WorkshopFolder, workshopId))
        {
            if (IsWorkshopDirReady(dir)) { alreadyHave = true; break; }
        }

        return await AcquireViaSubscribeAsync(workshopId, title, settings, alreadyHave, progress, ct);
    }

    /// How an AcquireAsync got Steam's copy (Took): `Direct` = the chosen mode's own way, or the sign-in standing in for the
    /// Steam app; `SteamApp` = the Steam client because the user handed its Steam to-do entry to the Steam app ("Let the Steam
    /// app do all N"); `Page` = the item's page in the Steam app, where the user subscribed.
    public enum Route { Direct, SteamApp, Page }

    // items whose last AcquireAsync ended on a route other than Direct
    static readonly System.Collections.Concurrent.ConcurrentDictionary<string, Route> _took = new(StringComparer.Ordinal);

    /// The route the item's AcquireAsync that just returned took. Asked once, right after it returns: a preset's base follows
    /// it (PresetDownloads.FetchBaseAsync): after the Steam client's subscribe (no required-items prompt) the client again,
    /// after the page Steam's own required-items prompt there.
    public static Route Took(string workshopId) => _took.TryRemove(workshopId, out var r) ? r : Route.Direct;

    /// How "Download without subscribing" would get an item: `Route` = the download mode's own way ("steamapp", "subscribe"),
    /// or null with `Missing` = why not, in the user's words (the menu shows it on the disabled entries).
    [Liascape.Web.ApiShape] public sealed record OneOffRoute(string? Route, string? Missing);

    public const string OneOffSignIn = "Sign in to Steam to download without subscribing";

    /// The way a one-off copy is fetched (the Browse sidebar's right-click "Download without subscribing"): the chosen download
    /// mode's own (Blocked). "Use the Steam app": the running client's DownloadItem, the sign-in when the client can't
    /// (AcquireOneOffAsync). "Subscribe with Steam login": the sign-in's subscribe → Steam's copy → unsubscribe, so none signed
    /// out: a page can only subscribe, so it never stands in. Pure: the caller reads the settings and the secret store.
    /// Guard: steam-selftest "one-off route", test-steam-signin.sh § 2 (one-off), probe-steam side:oneOff:modes
    public static OneOffRoute OneOffRouteOf(string mode, bool steamSignIn) =>
        BlockedFor(mode, steamSignIn, WorkshopAction.OneOff) is { } why ? new(null, why)
        : mode == "steamapp" ? new("steamapp", null)
        : new("subscribe", null);

    public static OneOffRoute OneOffRouteFor(AppSettings s) => OneOffRouteOf(s.WorkshopDownloadMode, SteamAuthService.HasUsableSignIn(s));

    /// A one-off's fetched folder (Steam's), for the library to copy. `Subscribed` = the route subscribed
    /// to fetch it: once the library's copy is made the caller hands that back (LetGoOfOneOff) — the copy first, since Steam
    /// deletes its folder after the unsubscribe.
    public sealed record OneOffFetch(string Dir, bool Subscribed);

    /// "Download without subscribing": a one-off copy for the library that nothing updates, fetched by the download mode's own
    /// route (OneOffRouteOf); a Steam client that can't do it hands it to the sign-in when one is usable, else it fails with the
    /// client's reason. It never opens a Steam page or a to-do entry and never takes an item out of the unsubscribe queue;
    /// a subscription the user already had is copied and left alone. Steam's folder of an item that isn't a subscription
    /// (DownloadItem's, or one about to be unsubscribed) is blocked from auto-import until Steam removes it. Without a route it
    /// fails with why. Guard: test-steam-signin.sh § 2 (one-off), § 3 j.
    public static async Task<OneOffFetch> AcquireOneOffAsync(string workshopId, AppSettings settings,
        IProgress<(double Progress, string Status)>? progress, CancellationToken ct)
    {
        var route = OneOffRouteFor(settings);
        if (route.Route == null)
        {
            Console.WriteLine($"workshop: {workshopId}: no way to download it without subscribing — {route.Missing}");
            throw new InvalidOperationException(route.Missing);
        }
        Console.WriteLine($"workshop: {workshopId}: downloading without subscribing (via {route.Route})");
        UnblockSubscribedAgain(settings); // the user's own subscription, made on Steam itself: copied and left alone
        WorkshopUnsubQueue.BeginFetch(workshopId);
        try
        {
            if (route.Route == "steamapp")
                try { return await OneOffViaSteamAppAsync(workshopId, settings, progress, ct); }
                catch (SteamAppFailedException) when (SteamAuthService.HasUsableSignIn(settings))
                { Console.WriteLine($"workshop: {workshopId}: downloading it without subscribing with the Steam sign-in instead"); }
            return await OneOffViaSignInAsync(workshopId, settings, progress, ct);
        }
        finally { WorkshopUnsubQueue.EndFetch(workshopId); }
    }

    // the Steam client couldn't do it (not running, Wallpaper Engine not owned, Steam refused): the next step of the fallback
    // order may take it (docs/decisions.md § "Offer two Workshop download modes, the Steam page the last resort")
    sealed class SteamAppFailedException(string message) : InvalidOperationException(message) { }

    /// Unsubscribes what a one-off subscribed only to fetch it: the unsubscribe queue and its drain, at once (no Undo window: the
    /// user never asked for the subscription), by the drain's fallback order (DrainUnsubQueueAsync). The drain marks it
    /// blocked. It is part of the download, so the drain reports
    /// no progress for it (the top bar's "Unsubscribing" count is for the user's own unsubscribes). Guard: test-steam-signin.sh § 2
    /// (one-off), § 3 j.
    public static void LetGoOfOneOff(string workshopId)
    {
        // its block is gone: wanted again meanwhile (a Subscribe, a download that subscribes, an Undo all Unblock it) — the
        // subscription is the user's now and stays, however long the one-off waited (Steam's cooldown can hold it minutes).
        // Guard: test-steam-signin.sh § 2 "a one-off held while the user subscribes the same item"
        if (!WorkshopUnsubQueue.SnapshotBlockedSet().Contains(workshopId))
        {
            Console.WriteLine($"workshop: {workshopId}: copied without subscribing — subscribed meanwhile, so its subscription stays");
            return;
        }
        Console.WriteLine($"workshop: {workshopId}: copied without subscribing — unsubscribing the subscription that fetched it");
        WorkshopUnsubQueue.AddPending([workshopId], quiet: true);
        SteamOps.StartDrain();
    }

    // "Use the Steam app": DownloadItem fetches it with no subscription. A client that won't download an unsubscribed item →
    // subscribe through it instead (LetGoOfOneOff then unsubscribes through it too). A client that can't do it throws
    // SteamAppFailedException (SteamClientUgc.FailureMessage), for the sign-in to take over.
    private static async Task<OneOffFetch> OneOffViaSteamAppAsync(string workshopId, AppSettings settings,
        IProgress<(double, string)>? progress, CancellationToken ct)
    {
        // blocked while Steam's folder appears, so an auto-import meanwhile doesn't link it
        bool blockedHere = !WorkshopSubOps.IsSubscribed(workshopId) && WorkshopUnsubQueue.Block(workshopId);
        try
        {
            var r = await SteamClientUgc.DownloadAsync(workshopId, settings, progress, ct);
            if (r.Folder != null)
            {
                if (!r.WasSubscribed) WorkshopUnsubQueue.Block(workshopId);
                else if (blockedHere) WorkshopUnsubQueue.DropBlock(workshopId); // the user's own subscription
                return new(MediaOrThrow(workshopId, r.Folder), false);
            }
            if (r.Refused && !r.WasSubscribed)
            {
                Console.WriteLine($"workshop: {workshopId}: the Steam app won't download it unsubscribed — subscribing to fetch it, then unsubscribing");
                var sub = await SteamClientUgc.SubscribeAsync(workshopId, settings, progress, ct);
                if (sub.Folder != null)
                {
                    try { return new(MediaOrThrow(workshopId, sub.Folder), true); }
                    catch { LetGoOfOneOff(workshopId); throw; }
                }
                r = r with { Fallback = sub.Fallback };
            }
            var why = r.Fallback ?? (r.Refused ? "Steam won't download it" : null);
            Console.WriteLine($"workshop: {workshopId}: the Steam app couldn't download it — {why}");
            throw new SteamAppFailedException(SteamClientUgc.FailureMessage(why));
        }
        catch when (blockedHere && !WorkshopUnsubQueue.SnapshotPending().Contains(workshopId))
        {
            WorkshopUnsubQueue.DropBlock(workshopId);
            throw;
        }
    }

    // "Subscribe with Steam login": the sign-in subscribes, Steam's client downloads it like any subscription, and the caller
    // unsubscribes once the library has its copy. An item the user already has subscribed: only its copy, nothing sent.
    private static async Task<OneOffFetch> OneOffViaSignInAsync(string workshopId, AppSettings settings,
        IProgress<(double, string)>? progress, CancellationToken ct)
    {
        const string waiting = "Waiting for Steam to download it…";
        if (WorkshopSubOps.IsSubscribed(workshopId))
            return new(await WaitForSteamCopyAsync(workshopId, settings, progress, ct, null, waiting, null), false);
        bool blockedHere = WorkshopUnsubQueue.Block(workshopId);
        string? failed = null;
        try
        {
            var cookie = await SteamAuthService.GetCookieAsync(settings, ct);
            if (string.IsNullOrWhiteSpace(cookie)) failed = SignInFailure.NotSignedIn;
            else await HeldSubscribeAsync(workshopId, cookie, progress, "Subscribing on Steam to fetch it…", ct);
        }
        catch (SteamSignInRejectedException) { failed = SignInFailure.SignedOut; }
        catch (InvalidOperationException e) { failed = e.Message; } // Steam rejected it: its own words say what to do
        catch (Exception e) when (e is not (OperationCanceledException or SteamRateLimitException))
        { failed = SignInFailure.Unusable; Console.WriteLine($"workshop: {workshopId}: the sign-in failed ({e.Message})"); }
        catch { if (blockedHere) WorkshopUnsubQueue.DropBlock(workshopId); throw; }
        if (failed != null)
        {
            if (blockedHere) WorkshopUnsubQueue.DropBlock(workshopId);
            Console.WriteLine($"workshop: {workshopId}: not downloaded without subscribing — {failed}");
            throw new InvalidOperationException(failed);
        }
        try { return new(await WaitForSteamCopyAsync(workshopId, settings, progress, ct, null, waiting, null), true); }
        catch { LetGoOfOneOff(workshopId); throw; }
    }

    // Steam's folder for it, holding a video or a scene; else why it's no use here
    internal static string MediaOrThrow(string workshopId, string folder)
    {
        if (TryGetMediaPath(folder) != null) return folder;
        Console.WriteLine($"workshop: {workshopId}: Steam installed it at {folder} but there's no video or scene in it");
        throw new InvalidOperationException("Steam installed it, but there's no video or scene in it — a web or application wallpaper can't play here.");
    }

    /// The user skipped (or stopped) this item in the Steam to-do: its /download ends as skipped, not failed.
    public sealed class SkippedException(string workshopId) : Exception($"Skipped {workshopId} in the Steam to-do") { }

    /// A download's status while it waits for its page in the Steam to-do (Web/SteamTodo.cs) — the card says "In the Steam to-do".
    public const string InSteamTodo = "In the Steam to-do — its page opens in Steam when it's its turn…";

    /// The status a download shows while its page waits in the Steam app (the fallback order's last step).
    public const string OpenedInSteam = "Opened in Steam: subscribe there and it downloads here";

    // A real Steam subscription, by the fallback order (docs/decisions.md § "Offer two Workshop download modes, the Steam page
    // the last resort"), each step only when the one before can't do it: the chosen mode ("Use the Steam app": the running
    // Steam client; "Subscribe with Steam login": the community endpoint the website's Subscribe button calls, with the
    // sign-in); under "Use the Steam app" the sign-in when one is usable (the user gave it that trust by signing in); then the
    // item's page in the Steam app (steam://url/CommunityFilePage/<id>) through the Steam to-do, where the user clicks
    // Subscribe: it gives Liascape nothing, so it never exceeds the trust chosen. Nothing else stands in. A rate limit holds the
    // download until the cooldown ends (HeldSubscribeAsync): it's Steam limiting this connection, not a way that can't work. Steam then syncs + auto-updates the item like any
    // subscription, and the running Steam client downloads it to a workshop/content/431960 dir which we poll for.
    // Guard: test-steam-signin.sh § 2 (the fallback order), § 3 b., d.
    private static async Task<string> AcquireViaSubscribeAsync(
        string workshopId,
        string? title,
        AppSettings settings,
        bool alreadyHave,
        IProgress<(double, string)>? progress,
        CancellationToken ct)
    {
        var why = new System.Collections.Generic.List<string>(); // what the steps before the page couldn't do (the log's words)
        if (settings.WorkshopDownloadMode == "steamapp")
        {
            var viaClient = await SteamClientUgc.SubscribeAsync(workshopId, settings, progress, ct);
            if (viaClient.Folder != null)
            {
                WorkshopUnsubQueue.Unblock(workshopId);
                return MediaOrThrow(workshopId, viaClient.Folder);
            }
            why.Add($"the Steam app couldn't subscribe it ({viaClient.Fallback ?? "Steam didn't answer"})");
        }
        if (SteamAuthService.HasUsableSignIn(settings))
        {
            if (why.Count > 0) Console.WriteLine($"workshop: {workshopId}: {why[0]} — subscribing with the Steam sign-in instead");
            if (await SignInSubscribeAsync(workshopId, settings, progress, "Subscribing on Steam…", hold: true, ct) is not { } failed)
            {
                WorkshopUnsubQueue.Unblock(workshopId); // deliberately (re-)subscribing: off pending + blocked
                return await WaitForSteamCopyAsync(workshopId, settings, progress, ct, null, "Subscribed — waiting for Steam to download…", null);
            }
            why.Add($"the sign-in couldn't subscribe it ({failed})");
        }
        else why.Add(settings.SteamSignInRejected ? "Steam turned the sign-in down" : "not signed in to Steam");
        string because = string.Join(", and ", why);
        WorkshopUnsubQueue.Unblock(workshopId);
        // Steam already has it on disk (subscribed earlier): nothing to click
        if (alreadyHave)
            foreach (var dir in ExistingWorkshopDirs(settings.WorkshopFolder, workshopId))
                if (IsWorkshopDirReady(dir)) { Console.WriteLine($"workshop: {workshopId}: {because} — Steam already has it, imported"); return dir; }

        // the item's page in the Steam app, through the Steam to-do, one page at a time app-wide: given N pages at once, Steam
        // shows one and loses the rest (docs/decisions.md § "Queue the Steam pages the user must click, one at a time, advanced
        // by Next")
        var todo = SteamTodo.EnqueueSubscribe(workshopId, title, hasDownload: true, out bool openFailed);
        if (openFailed)
        {
            Console.WriteLine($"workshop: {workshopId}: {because}, and the Steam app couldn't be opened");
            throw new InvalidOperationException("Couldn't open the wallpaper's page in the Steam app (xdg-open steam://…). Start Steam and try again.");
        }
        Console.WriteLine($"workshop: {workshopId}: {because} — its Steam page, in the Steam to-do, waiting for the download");
        return await WaitForSteamCopyAsync(workshopId, settings, progress, ct, todo, OpenedInSteam, because);
    }

    // The sign-in's subscribe: null = Steam took it, else why not (SignInFailure's words, or Steam's own when it turned the
    // subscribe down). A download's (`hold`) waits out a rate limit (HeldSubscribeAsync); the sidebar's Subscribe, which
    // imports nothing, throws it, as a cancel does.
    private static async Task<string?> SignInSubscribeAsync(string workshopId, AppSettings settings, IProgress<(double, string)>? progress,
        string status, bool hold, CancellationToken ct)
    {
        try
        {
            var cookie = await SteamAuthService.GetCookieAsync(settings, ct);
            if (string.IsNullOrWhiteSpace(cookie)) return SignInFailure.NotSignedIn;
            if (hold) await HeldSubscribeAsync(workshopId, cookie, progress, status, ct);
            else
            {
                progress?.Report((-1, status));
                await SubscribeAsync(workshopId, cookie, subscribe: true, ct);
            }
            return null;
        }
        catch (SteamRateLimitException) { throw; }
        catch (OperationCanceledException) { throw; }
        catch (SteamSignInRejectedException) { return SignInFailure.SignedOut; }
        catch (InvalidOperationException e) { return e.Message; } // Steam rejected it (SubscribeAsync)
        catch (Exception e) { Console.WriteLine($"workshop: {workshopId}: the sign-in failed ({e.Message})"); return SignInFailure.Unusable; }
    }

    /// A download's status while Steam's cooldown holds it (SteamCooldownHold): the card shows the cooldown's words and
    /// countdown (app/ui/src/components/DownloadStep.tsx), the event carries `cooldownMs` (Web/AppOps.cs DownloadAsync).
    public const string CooldownHeld = "Held: Steam is limiting requests from this connection";
    /// …and once the cooldown is over, while the downloads held before it go first
    public const string CooldownTurn = "Waiting for the downloads before it…";

    // The sign-in's subscribe of a download: refused for Steam's cooldown, it waits for the end in the downloads' queue and
    // sends it again then (SteamCooldownHold), never "Download failed: Steam rate-limited the request". A cancel ends the wait.
    // After a wait it reads the sign-in again: one signed out meanwhile → SignInFailure.NotSignedIn (the order's next step),
    // another account's → that one's cookie; the cookie read before the wait is never sent.
    // Guard: scripts/test-steam-signin.sh § 2 "cooldown hold", "signed out while held"
    private static Task HeldSubscribeAsync(string workshopId, string cookie, IProgress<(double, string)>? progress, string status, CancellationToken ct)
    {
        bool waited = false;
        return SteamCooldownHold.RunAsync(async () =>
        {
            if (waited)
            {
                var now = await SteamAuthService.GetCookieAsync(SettingsService.Load(), ct);
                if (string.IsNullOrWhiteSpace(now)) throw new InvalidOperationException(SignInFailure.NotSignedIn);
                cookie = now;
            }
            progress?.Report((-1, status));
            await SubscribeAsync(workshopId, cookie, subscribe: true, ct);
        }, cooling =>
        {
            waited = true;
            if (cooling) Console.WriteLine($"workshop: {workshopId}: held — Steam is limiting requests from this connection; it goes again when that ends");
            progress?.Report((-1, cooling ? CooldownHeld : CooldownTurn));
        }, ct);
    }

    // Waits for Steam's copy of the item: its media in a Workshop root, steady across two polls, then that folder. `todo` = its Steam to-do entry (its Skip / Stop / "Let the Steam app do all
    // N" end the wait; ended here either way); `why` = it waits on the user's click in the Steam app (the timeout says so).
    private static async Task<string> WaitForSteamCopyAsync(string workshopId, AppSettings settings, IProgress<(double, string)>? progress,
        CancellationToken ct, SteamTodo.Entry? todo, string waitingFor, string? why)
    {
        int maxWaitMs = MaxWaitMs;
        int pollMs = PollMs;
        int waited = 0;
        // the last size seen PER media path: the roots can name one folder twice (Steam's
        // ~/.local/share/Steam/…/content/431960 a symlink to another library's — both paths polled), and one shared
        // "last" slot would alternate between them every poll, so the size never matches twice → a 10-min hang
        var lastSize = new System.Collections.Generic.Dictionary<string, long>(StringComparer.Ordinal);
        // the step the card shows (a bare "Downloading…" for a minute on a big item looks like a hang; docs/decisions.md §
        // "Report Workshop download phases, not a percent"). Phases only, no percent: Steam may reserve a staged file's full size before writing it.
        string? shown = null;
        void Phase(string s) { if (s != shown) { shown = s; progress?.Report((-1, s)); } }
        bool delivered = false, viaClient = false;
        var entry = todo;
        try
        {
            while (true)
            {
                ct.ThrowIfCancellationRequested();
                var wake = todo?.Wake;
                switch (todo?.Outcome)
                {
                    case SteamTodo.Outcome.Skipped: throw new SkippedException(workshopId);
                    case SteamTodo.Outcome.UseSteamApp:
                        // "Let the Steam app do all N" — the Steam client subscribes it (one helper at a time, app-wide)
                        todo = null; shown = null;
                        var client = await SteamClientUgc.SubscribeAsync(workshopId, settings, progress, ct);
                        if (client.Folder == null)
                            throw new InvalidOperationException($"The Steam app couldn't subscribe to it — {client.Fallback}");
                        viaClient = true;
                        if (TryGetMediaPath(client.Folder) != null) { delivered = true; return client.Folder; }
                        continue; // Steam's folder without the media we expect: the usual folders' poll decides
                }
                // still waiting for its page's turn: no 10-minute clock yet (item 5 of a bulk download would time out queued)
                bool queued = todo is { IsCurrent: false, Outcome: SteamTodo.Outcome.Waiting };
                bool arrived = false;
                foreach (var dir in ExistingWorkshopDirs(settings.WorkshopFolder, workshopId))
                {
                    var media = TryGetMediaPath(dir);
                    if (media == null) continue;
                    arrived = true;
                    long size = SafeLen(media);
                    // only accept once the media file has stopped growing (size stable across two polls)
                    // AND is non-empty — guards against importing a still-downloading partial file.
                    if (size > 0 && lastSize.TryGetValue(media, out var prev) && prev == size) { delivered = true; return dir; }
                    lastSize[media] = size;
                }
                if (arrived) Phase(SteamFinishing);
                else if (SteamStaging(settings.WorkshopFolder, workshopId)) Phase(SteamDownloading);
                else Phase(queued ? InSteamTodo : waitingFor);
                if (!queued && (waited += pollMs) > maxWaitMs)
                    throw new TimeoutException(why == null
                        ? $"Subscribed to {workshopId} but Steam hasn't downloaded it yet. Make sure Steam is running and signed in."
                        : $"Steam didn't download {workshopId} within 10 minutes. Click Subscribe on the page Steam opened (Steam has to be " +
                          "running and signed in), then download it again.");
                if (wake == null) await Task.Delay(pollMs, ct);
                else await Task.WhenAny(Task.Delay(pollMs, ct), wake); // a Skip / its turn wakes it at once
            }
        }
        finally
        {
            if (entry != null) SteamTodo.Finish(entry, delivered);
            // only a delivered item: AcquireAsync's caller reads it next (Took)
            if (delivered && (viaClient || entry != null)) _took[workshopId] = viaClient ? Route.SteamApp : Route.Page;
        }
    }

    /// Why the sign-in couldn't be used, and what to do (a one-off's failure; the log's words before the page).
    public static class SignInFailure
    {
        public const string Where = "Settings → Getting Workshop wallpapers";
        public const string NotSignedIn = $"Not signed in to Steam. Sign in under {Where}.";
        public const string SignedOut = $"Steam signed this app out. Sign in again under {Where}.";
        public const string Unusable = $"The Steam sign-in couldn't be used. Sign in again under {Where}.";
    }

    public const string SteamDownloading = "Steam is downloading it…";
    public const string SteamFinishing = "Steam is finishing…";

    // Is Steam downloading this item now? It stages a Workshop download in <library>/steamapps/workshop/downloads/431960/<id>
    // and moves it to content/431960/<id> at the end (Steam's content_log: "starting commit from …downloads/431960 to
    // …content/431960"). Each content root's sibling — a symlinked root's textual parent may not exist, the real library's does.
    private static bool SteamStaging(string workshopBasePath, string workshopId)
    {
        foreach (var root in WorkshopContentRoots(workshopBasePath))
        {
            var content = Path.GetDirectoryName(Path.TrimEndingDirectorySeparator(root)); // …/workshop/content
            var workshop = content == null ? null : Path.GetDirectoryName(content);       // …/workshop
            if (workshop != null && Directory.Exists(Path.Combine(workshop, "downloads", "431960", workshopId))) return true;
        }
        return false;
    }

    // The poll interval (3 s); LIASCAPE_WORKSHOP_POLL_MS shortens it for the hermetic test.
    internal static int PollMs =>
        int.TryParse(Environment.GetEnvironmentVariable("LIASCAPE_WORKSHOP_POLL_MS"), out var ms) && ms is >= 100 and <= 3000 ? ms : 3000;

    // The longest wait for Steam's copy once it's an item's turn (10 min); LIASCAPE_WORKSHOP_WAIT_MS shortens it for the
    // hermetic test (a preset's base that never arrives).
    internal static int MaxWaitMs =>
        int.TryParse(Environment.GetEnvironmentVariable("LIASCAPE_WORKSHOP_WAIT_MS"), out var ms) && ms is >= 1000 and <= 600_000 ? ms : 600_000;

    /// Waits for Steam's folder of an item that something else already asked Steam for (a preset's base: Steam's own
    /// required-items prompt on the preset's page), with no page and no Steam to-do entry, up to MaxWaitMs; then that folder.
    /// A timeout throws TimeoutException.
    public static Task<string> WaitForSteamDeliveryAsync(string workshopId, AppSettings settings, IProgress<(double, string)>? progress,
        string waiting, CancellationToken ct) => WaitForSteamCopyAsync(workshopId, settings, progress, ct, null, waiting, null);

    /// Opens a steam:// URL in the Steam app (`xdg-open`, which starts Steam when it isn't running), detached in its own
    /// session so the app's process group (a dev unit restart, Ctrl+C) never takes Steam down with it. False = couldn't start it.
    public static bool OpenInSteamApp(string steamUrl)
    {
        try
        {
            var psi = new ProcessStartInfo("setsid") { UseShellExecute = false };
            psi.ArgumentList.Add("sh");
            psi.ArgumentList.Add("-c");
            psi.ArgumentList.Add("exec xdg-open \"$0\" </dev/null >/dev/null 2>&1");
            psi.ArgumentList.Add(steamUrl);
            Process? p;
            try { p = Process.Start(psi); }
            catch (System.ComponentModel.Win32Exception) { p = Process.Start(new ProcessStartInfo("xdg-open", steamUrl) { UseShellExecute = false }); } // no setsid
            if (p == null) return false;
            _ = p.WaitForExitAsync().ContinueWith(_ => p.Dispose()); // reap it
            return true;
        }
        catch (Exception e) { Console.WriteLine($"workshop: couldn't open {steamUrl}: {e.Message}"); return false; }
    }

    // Obtains a valid steamLoginSecure (auto-minted from the stored refresh token, or manual paste)
    // then subscribes/unsubscribes. This is the entry point callers use.
    public static async Task SetSubscribedAsync(string workshopId, AppSettings settings, bool subscribe, CancellationToken ct = default)
    {
        var cookie = await SteamAuthService.GetCookieAsync(settings, ct);
        if (string.IsNullOrWhiteSpace(cookie))
            throw new InvalidOperationException(
                "Not signed in to Steam. Sign in under Settings → Getting Workshop wallpapers (QR or password).");
        await SubscribeAsync(workshopId, cookie, subscribe, ct);
    }

    // POST to /sharedfiles/subscribe (or /unsubscribe). sessionid is CSRF: it must match between
    // the cookie and the form field, but its value is arbitrary — we generate one. steamLoginSecure
    // is the real auth token (the user's logged-in web session).
    public static async Task SubscribeAsync(string workshopId, string steamLoginSecure, bool subscribe, CancellationToken ct = default)
    {
        if (string.IsNullOrWhiteSpace(steamLoginSecure) || string.IsNullOrWhiteSpace(workshopId)) return;
        string sessionId = Guid.NewGuid().ToString("N")[..24];
        string action = subscribe ? "subscribe" : "unsubscribe";

        // The cookie value must be URL-encoded: the `||` between steamid and token becomes %7C%7C
        // (matches the browser's encodeURIComponent). Normalize first (Unescape→Escape) so both a
        // raw minted value and an already-encoded pasted value end up encoded exactly once.
        string cookieValue = Uri.EscapeDataString(Uri.UnescapeDataString(steamLoginSecure.Trim()));

        using var req = new HttpRequestMessage(HttpMethod.Post,
            $"{SteamCommunity.Base}/sharedfiles/{action}");
        req.Headers.Add("User-Agent", HttpClientProvider.UserAgent);
        req.Headers.Add("Cookie", $"sessionid={sessionId}; steamLoginSecure={cookieValue}");
        req.Content = new FormUrlEncodedContent(new System.Collections.Generic.Dictionary<string, string>
        {
            ["id"] = workshopId,
            ["appid"] = "431960",
            ["sessionid"] = sessionId,
        });

        HttpResponseMessage resp;
        try { resp = await SteamGate.SendAsync(req, SteamGate.Kind.Interactive, ct); } // spaced app-wide; a cooldown sends nothing
        catch (SteamCooldownException) { throw new SteamRateLimitException(); }
        using var _resp = resp;
        var body = await resp.Content.ReadAsStringAsync(ct);

        // Rate-limited → distinct exception so the drain can stop early instead of hammering the
        // rest of the queue (they'd all 429 too). 429, or Steam's 403 + empty/"too many" body.
        if ((int)resp.StatusCode == 429) throw new SteamRateLimitException(); // the gate already started the cooldown
        if (resp.StatusCode == System.Net.HttpStatusCode.Forbidden && body.Contains("too many", StringComparison.OrdinalIgnoreCase))
        { SteamGate.Trip(); throw new SteamRateLimitException(); } // Steam's 403 flavour: start the app-wide cooldown too

        // Steam returns {"success":1} on success (1 also = already in that state). Anything else
        // (non-2xx, or a success code that isn't 1) means the request didn't take.
        bool ok = resp.IsSuccessStatusCode && (body.Length == 0 || SaysSuccess(body));
        if (!ok)
            throw new InvalidOperationException(
                "Steam rejected the subscribe request — your login may be expired. " +
                "Sign in again under Settings → Getting Workshop wallpapers." +
                $" [{(int)resp.StatusCode} {(body.Length > 120 ? body[..120] : body)}]");
    }

    // `success` is one of Steam's result numbers, read whole: 10, 15 (no permission) and 16 (timed out) start with a 1 too.
    // Guard: test-steam-signin.sh § 2b "an unsubscribe Steam refuses stays queued"
    static bool SaysSuccess(string body)
    {
        try
        {
            using var doc = JsonDocument.Parse(body);
            return doc.RootElement.ValueKind == JsonValueKind.Object && doc.RootElement.TryGetProperty("success", out var r)
                && r.ValueKind == JsonValueKind.Number && r.TryGetInt32(out var n) && n == 1;
        }
        catch (JsonException) { return false; }
    }

    // Thrown when Steam rate-limits a subscribe/unsubscribe; signals the drain to back off.
    public sealed class SteamRateLimitException : Exception
    {
        public SteamRateLimitException() : base("Steam rate-limited the request.") { }
    }

    // Roots (…/431960) of every place workshop content can live: configured WE path,
    // standard + Flatpak + snap Steam, and each libraryfolders.vdf library. Parse the vdf once and reuse
    // across many ids (the prune pass does this).
    private static System.Collections.Generic.List<string> WorkshopContentRoots(string workshopBasePath)
    {
        string home = Environment.GetFolderPath(Environment.SpecialFolder.UserProfile);
        var roots = new System.Collections.Generic.List<string>();
        if (!string.IsNullOrEmpty(workshopBasePath)) roots.Add(workshopBasePath); // already …/431960
        roots.Add(Path.Combine(home, ".local/share/Steam/steamapps/workshop/content/431960"));
        roots.Add(Path.Combine(home, ".var/app/com.valvesoftware.Steam/.local/share/Steam/steamapps/workshop/content/431960"));
        roots.Add(Path.Combine(home, "snap/steam/common/.local/share/Steam/steamapps/workshop/content/431960"));
        foreach (var libRoot in ReadSteamLibraryRoots())
            roots.Add(Path.Combine(libRoot, "steamapps/workshop/content/431960"));
        return roots;
    }

    /// The Workshop roots, all Steam's (the WE folder setting, standard + Flatpak + snap Steam, every library). Its folder in one of
    /// them = Steam has it subscribed (until an unsubscribe makes Steam delete it).
    public static System.Collections.Generic.List<string> SteamWorkshopRoots(string workshopBasePath) => WorkshopContentRoots(workshopBasePath);

    /// Is the item on disk in Steam's hands: its folder in a Steam Workshop root, or Steam's staging folder for it (a download
    /// under way)? The Steam to-do's "Steam delivered it" signal (Web/SteamTodo.cs) — disk only, never the Steam client.
    public static bool ItemOnDisk(string workshopBasePath, string workshopId) =>
        WorkshopFolderExists(SteamWorkshopRoots(workshopBasePath), workshopId) || SteamStaging(workshopBasePath, workshopId);

    /// Does Steam have this item in one of its own Workshop folders? (pass SteamWorkshopRoots once for many ids)
    public static bool InSteamWorkshop(System.Collections.Generic.List<string> steamRoots, string workshopId) => WorkshopFolderExists(steamRoots, workshopId);

    /// What the Browse sidebar's Subscribe did: Subscribed = Steam took it (the Steam client, or the sign-in's web call);
    /// else Todo = it waits in the Steam to-do for the user's click + Next.
    public sealed record SubscribeOnlyResult(bool Subscribed, string Message, SteamTodo.Entry? Todo = null);

    /// Subscribe WITHOUT importing anything into the library (the sidebar's subscribe/unsubscribe button), by the fallback order
    /// (AcquireViaSubscribeAsync): the Steam client under `steamapp` (it waits for the install, reporting Steam's bytes), the
    /// sign-in's subscribe call under `subscribe` and as the Steam app's backup when usable (done — Steam downloads it by
    /// itself), else a Steam to-do subscribe entry without a download (the user clicks Subscribe on its page, then Next).
    /// Unblocks the id (wanted again). A rate limit throws (no page — it's Steam limiting this connection).
    /// `viaSteamApp`: the Steam client's way whatever the saved mode, and only it — for the base of a preset the Steam to-do's
    /// "Let the Steam app do all N" subscribed (the user's own switch for that batch; PresetDownloads.SubscribeBaseAsync).
    /// Guard: test-steam-signin.sh § 2 (the fallback order), § 3 i.
    public static async Task<SubscribeOnlyResult> SubscribeOnlyAsync(string workshopId, string? title, AppSettings settings,
        IProgress<(double, string)>? progress, CancellationToken ct, bool viaSteamApp = false)
    {
        if (!viaSteamApp && Blocked(settings, WorkshopAction.Subscribe) is { } blocked) throw new InvalidOperationException(blocked);
        WorkshopUnsubQueue.Unblock(workshopId);
        SteamTodo.DropUnsubscribe(workshopId); // its unsubscribe still waited in the Steam to-do: nothing to click any more
        string? because = null;
        if (viaSteamApp || settings.WorkshopDownloadMode == "steamapp")
        {
            var r = await SteamClientUgc.SubscribeAsync(workshopId, settings, progress, ct);
            if (r.Folder != null)
            {
                Console.WriteLine($"workshop: {workshopId}: subscribed through the Steam client (Subscribe, no download)");
                return new(true, "Subscribed — Steam has it");
            }
            Console.WriteLine($"workshop: {workshopId}: the Steam app couldn't subscribe it — {r.Fallback}");
            if (viaSteamApp) return new(false, SteamClientUgc.FailureMessage(r.Fallback));
            because = $"the Steam app couldn't ({r.Fallback ?? "Steam didn't answer"})";
        }
        if (SteamAuthService.HasUsableSignIn(settings))
        {
            if (await SignInSubscribeAsync(workshopId, settings, progress, "Subscribing on Steam…", hold: false, ct) is not { } failed)
            {
                Console.WriteLine($"workshop: {workshopId}: subscribed with the sign-in (Subscribe, no download)");
                return new(true, "Subscribed — Steam downloads it by itself");
            }
            because = (because == null ? "" : because + ", and ") + $"the sign-in couldn't ({failed})";
        }
        Console.WriteLine($"workshop: {workshopId}: {because ?? "not signed in to Steam"} — its Steam page, in the Steam to-do");
        var todo = SteamTodo.EnqueueSubscribe(workshopId, title, hasDownload: false, out bool openFailed);
        if (openFailed)
            throw new InvalidOperationException("The Steam app couldn't be opened (xdg-open steam://…) — open the item on Steam and subscribe there.");
        const string msg = "Click Subscribe in Steam, then Next…";
        progress?.Report((-1, msg));
        return new(false, msg, todo);
    }

    // All places a downloaded workshop item might already live (every Steam library).
    private static System.Collections.Generic.IEnumerable<string> ExistingWorkshopDirs(
        string workshopBasePath, string workshopId)
    {
        var seen = new System.Collections.Generic.HashSet<string>(StringComparer.Ordinal);
        foreach (var root in WorkshopContentRoots(workshopBasePath))
        {
            var d = Path.Combine(root, workshopId);
            if (seen.Add(d)) yield return d;
        }
    }

    // Does any on-disk copy of this workshop item still exist? Pass precomputed roots to avoid
    // re-parsing libraryfolders.vdf per id (used by the prune pass).
    private static bool WorkshopFolderExists(System.Collections.Generic.List<string> roots, string workshopId)
    {
        foreach (var root in roots)
            if (Directory.Exists(Path.Combine(root, workshopId))) return true;
        return false;
    }

    /// What a drain did beyond the queue: how many items it opened in the Steam app, and what the user should hear.
    public sealed record DrainResult(int OpenedInSteam = 0, string? Message = null);

    /// The Workshop actions a download mode may or may not do (WorkshopDownloader.Blocked).
    public enum WorkshopAction { Download, Subscribe, Unsubscribe, OneOff }

    /// Why a Workshop action can't happen in the chosen download mode, else null: THE rule every action's endpoint refuses with
    /// (400, these words) and the UI mirrors up front, disabled with the same words (components/subscribeMode.ts actionBlocked).
    /// Every action falls back down the order (docs/decisions.md § "Offer two Workshop download modes, the Steam page the last
    /// resort") to the item's Steam page, which can subscribe and unsubscribe but never make a one-off copy: so the one action
    /// that can be blocked is "Subscribe with Steam login"'s one-off without a usable sign-in. "Use the Steam app"'s one-off
    /// fails at the click when neither the client nor a sign-in can do it. Pure. Guard: steam-selftest "action rule",
    /// test-steam-signin.sh § 2 (one-off), probe-steam side:oneOff:modes, side:blocked:download
    public static string? BlockedFor(string mode, bool usableSignIn, WorkshopAction a) =>
        mode == "subscribe" && !usableSignIn && a == WorkshopAction.OneOff ? OneOffSignIn : null;

    public static string? Blocked(AppSettings s, WorkshopAction a) => BlockedFor(s.WorkshopDownloadMode, SteamAuthService.HasUsableSignIn(s), a);

    /// Drains the unsubscribe queue: for each pending id, unsubscribe → mark blocked. We do NOT delete
    /// the workshop folder — Steam removes it (folder + acf entry) on its next sync, avoiding a stale
    /// acf/folder mismatch. `blocked` keeps AutoImport from re-importing the lingering folder until
    /// Steam cleans it. Throttled. Reports (done,total,id). By the fallback order (AcquireViaSubscribeAsync): the Steam
    /// client under "Use the Steam app"; the sign-in for what it left when one is usable, and under "Subscribe with Steam
    /// login"; the rest through each item's Steam page (<see cref="UnsubscribeInSteamApp"/>, the result's Message says what to
    /// click). A rate limit or an error the sign-in can't explain leaves the id queued for the next drain.
    /// Guard: steam-selftest "unsub, signed out", "unsub, sign-in rejected"; test-steam-signin.sh § 2, § 3 f.
    public static async Task<DrainResult> DrainUnsubQueueAsync(AppSettings settings, IProgress<(int Done, int Total, string CurrentId)>? progress, CancellationToken ct)
    {
        // ids whose unsubscribe already waits in the Steam to-do are the user's there (Next / Skip decide them)
        var inTodo = SteamTodo.QueuedUnsubscribes();
        // ids still in their Undo window wait for the drain at its end (SteamOps.DrainAfterUndoWindow)
        var pending = WorkshopUnsubQueue.SnapshotDue().FindAll(id => !inTodo.Contains(id));
        if (pending.Count == 0) return new DrainResult();
        // the progress is the user's own unsubscribes' only (a one-off's let-go is part of its download): they go first, so
        // "n of m" counts just them and a quiet one never moves it
        var quiet = WorkshopUnsubQueue.SnapshotQuiet();
        pending = [.. pending.Where(id => !quiet.Contains(id)), .. pending.Where(quiet.Contains)];
        int shown = pending.Count(id => !quiet.Contains(id));
        void Report(int done, int total, string id)
        {
            if (shown > 0 && !quiet.Contains(id)) progress?.Report((Math.Min(done, shown), shown, id));
        }
        // wanted again (a Subscribe: WorkshopUnsubQueue.Unblock) while its unsubscribe was out → subscribed again at the end. Never
        // an Undo: from an id's claim on, Undo is too late and says so (WorkshopUnsubQueue.Withdraw)
        var undone = new System.Collections.Generic.List<string>();
        try { return await DrainCoreAsync(); }
        finally
        {
            if (undone.Count > 0)
            {
                Console.WriteLine($"workshop: {string.Join(", ", undone)}: subscribed again while its unsubscribe was out — subscribing again");
                _ = ResubscribeAsync(undone, SettingsService.Load(), CancellationToken.None);
            }
        }
        async Task<DrainResult> DrainCoreAsync()
        {
        string because = "not signed in to Steam";
        // "Use the Steam app": the running Steam client unsubscribes itself; whatever it can't confirm → the steps below
        if (settings.WorkshopDownloadMode == "steamapp")
        {
            int total0 = pending.Count, n = 0;
            Report(0, total0, pending[0]);
            // claimed once the Steam client's turn is ours, not at the snapshot: an Undo while another helper held the turn
            // takes the id back and Steam never hears of it
            var (sent, confirmed, fallback) = await SteamClientUgc.UnsubscribeAsync(() => WorkshopUnsubQueue.Claim(pending), settings, id =>
            {
                // unsubscribed → Steam removes the folder; AutoImport keeps out meanwhile. Not pending any more = wanted again
                // while this ran → subscribe it again
                if (!WorkshopUnsubQueue.MarkBlocked(id)) lock (undone) undone.Add(id);
                Report(++n, total0, id);
            }, ct);
            pending = sent.Where(id => !confirmed.Contains(id)).ToList();
            if (pending.Count == 0 || ct.IsCancellationRequested) return new DrainResult();
            because = $"the Steam app couldn't ({fallback ?? "Steam didn't confirm it"})";
            Console.WriteLine($"workshop: unsubscribe {string.Join(", ", pending)}: {because}");
        }
        if (!SteamAuthService.HasUsableSignIn(settings))
            return UnsubscribeInSteamApp(settings, pending, settings.SteamSignInRejected ? "Steam turned the sign-in down" : because);
        int total = pending.Count, done = 0, failed = 0;
        for (int i = 0; i < pending.Count; i++)
        {
            var id = pending[i];
            if (ct.IsCancellationRequested) break;
            // claimed right before it's sent: an Undo since the snapshot (or during an earlier id's request) took it back
            if (WorkshopUnsubQueue.Claim([id]).Count == 0) { done++; continue; }
            Report(done, total, id);
            try
            {
                await SetSubscribedAsync(id, settings, subscribe: false, ct);
                if (!WorkshopUnsubQueue.MarkBlocked(id)) undone.Add(id); // unsubscribed → Steam deletes the folder; wanted again meanwhile → back
            }
            catch (SteamSignInRejectedException)
            {
                // Steam ended the sign-in mid-drain: the rest through their pages (the ones done before it stay done)
                WorkshopUnsubQueue.Release([id]);
                return UnsubscribeInSteamApp(settings, pending.GetRange(i, pending.Count - i), "Steam turned the sign-in down");
            }
            catch (SteamRateLimitException)
            {
                // Steam is limiting us — the rest of the queue would just fail too. Stop now; the
                // remaining ids stay pending (and blocked) and resume on the next drain.
                WorkshopUnsubQueue.Release([id]);
                return new DrainResult(0, "Steam is limiting requests from this connection. Liascape tries the rest again with your next unsubscribe.");
            }
            catch (Exception e)
            {
                // left queued for a later drain, and the user told below: the item is still subscribed
                WorkshopUnsubQueue.Release([id]);
                if (ct.IsCancellationRequested) break;
                failed++;
                Console.WriteLine($"workshop: {id}: the sign-in couldn't unsubscribe it ({e.Message})");
            }
            done++;
            Report(done, total, id);
            try { await Task.Delay(300, ct); } catch { break; } // throttle
        }
        // Guard: test-steam-signin.sh § 2b "…and the user is told"
        if (failed > 0)
            return new DrainResult(0, (total == 1 ? "Steam didn't take the unsubscribe, so it's still subscribed." : $"Steam didn't take {failed} of {total} unsubscribes.")
                + " Liascape tries again with your next unsubscribe.");
        return new DrainResult();
        }
    }

    /// Subscribe again to items an Undo brought back after Steam had already unsubscribed them, by the fallback order
    /// (AcquireViaSubscribeAsync): the Steam client (steamapp), the sign-in when usable, else each item's page in the Steam app
    /// through the Steam to-do. A rate limit sends nothing more and opens no page. Null = all done; else what the user should
    /// know (the status bar shows it).
    /// Guard: steam-selftest "undo's re-subscribe", "undo's re-subscribe, rate-limited", test-steam-signin.sh § 3 g.
    public static async Task<string?> ResubscribeAsync(System.Collections.Generic.IReadOnlyList<string> ids, AppSettings settings, CancellationToken ct,
        System.Collections.Generic.IReadOnlyDictionary<string, string>? titles = null)
    {
        if (ids.Count == 0) return null;
        bool signIn = SteamAuthService.HasUsableSignIn(settings);
        var toPage = new System.Collections.Generic.List<string>();
        // Steam limiting this connection is never a reason for the page (the order's rule): what the sign-in would have sent
        // stays unsent, and the words say so
        var limited = new System.Collections.Generic.List<string>();
        foreach (var id in ids)
        {
            if (settings.WorkshopDownloadMode == "steamapp")
            {
                SteamClientUgc.Result r;
                try { r = await SteamClientUgc.SubscribeAsync(id, settings, null, ct); }
                catch (Exception e) when (e is not OperationCanceledException) { r = new(null, e.Message); }
                if (r.Folder != null) { Console.WriteLine($"workshop: {id}: subscribed again through the Steam app (undo)"); continue; }
                Console.WriteLine($"workshop: {id}: the Steam app couldn't subscribe it again (undo) — {r.Fallback}");
            }
            if (signIn && limited.Count > 0) { limited.Add(id); continue; }
            if (signIn)
                try
                {
                    await SetSubscribedAsync(id, settings, subscribe: true, ct);
                    Console.WriteLine($"workshop: {id}: subscribed again with the sign-in (undo)");
                    continue;
                }
                catch (OperationCanceledException) { throw; }
                catch (SteamRateLimitException) { limited.Add(id); continue; }
                catch (Exception e) { Console.WriteLine($"workshop: {id}: re-subscribing with the sign-in failed (undo) — {e.Message}"); }
            toPage.Add(id);
        }
        if (limited.Count > 0)
            Console.WriteLine($"workshop: {string.Join(", ", limited)}: not subscribed again (undo) — Steam is limiting requests from this connection");
        string? limitedWords = limited.Count == 0 ? null
            : $"Undone, but Steam is limiting requests from this connection, so {(limited.Count == ids.Count ? (ids.Count == 1 ? "it isn't" : "they aren't") : limited.Count == 1 ? "1 of them isn't" : $"{limited.Count} of them aren't")} subscribed again. Subscribe later from the sidebar.";
        if (toPage.Count == 0) return limitedWords;
        // the Steam to-do: one page at a time, Next moves on (Steam shows only one of several pages opened at once)
        foreach (var id in toPage)
            SteamTodo.EnqueueSubscribe(id, titles != null && titles.TryGetValue(id, out var t) ? t : null, hasDownload: false, out _);
        Console.WriteLine($"workshop: {string.Join(", ", toPage)}: subscribing again through the Steam page (undo)");
        // the page route can't know whether the user clicked Unsubscribe there — the words cover both
        string pageWords = toPage.Count == 1
            ? "Undone. To keep it subscribed, click Subscribe on the page Steam opened (if it says Subscribed, you're set), then Next."
            : $"Undone. To keep them subscribed, click Subscribe on each of the {toPage.Count} pages the Steam to-do opens (any that say Subscribed are set).";
        return limitedWords == null ? pageWords : $"{limitedWords} {pageWords}";
    }

    /// The fallback order's last step for an unsubscribe: the ids Steam has in its own Workshop folders go into the Steam to-do (Web/SteamTodo.cs) — each
    /// one's page opens in the Steam app, one at a time, for the user to click Unsubscribe, then Next (never the subscriptions
    /// list of hundreds of items). Only those: the unsubscribe queue holds items deleted from the LIBRARY, and a library
    /// Workshop item is either a `local/<id>` link into Steam's folder (a subscription — its folder exists) or an owned
    /// `workshop/<id>` copy (a "Download without subscribing", never a subscription; docs/decisions.md
    /// § "Open an unsubscribe page only for items in a Steam Workshop folder"). The rest are blocked at once, no page. A queued id stays `pending` until the user's Next marks it blocked
    /// (AutoImport keeps the folder out until Steam removes it); Skip / Stop = kept subscribed (`Unblock`). Only ids still
    /// pending: they are claimed while they go in (the claim and Undo's Withdraw share a lock), so one an Undo took back since
    /// the drain's snapshot gets no entry and isn't blocked. Guard: steam-selftest "unsub, an id withdrawn since the drain's snapshot".
    internal static DrainResult UnsubscribeInSteamApp(AppSettings settings, System.Collections.Generic.List<string> ids, string why)
    {
        ids = WorkshopUnsubQueue.Claim(ids, dueOnly: false);
        var roots = SteamWorkshopRoots(settings.WorkshopFolder);
        var inSteam = ids.FindAll(id => WorkshopFolderExists(roots, id));
        foreach (var id in ids) if (!inSteam.Contains(id)) WorkshopUnsubQueue.MarkBlocked(id); // not a subscription: nothing to click
        if (inSteam.Count == 0) return new DrainResult();
        int queued; bool openFailed;
        // the entry exists before the claim ends: an Undo from then on drops it (AppOps.RestoreUndo → SteamTodo.DropUnsubscribe)
        try { (queued, openFailed) = SteamTodo.EnqueueUnsubscribes(inSteam); }
        finally { WorkshopUnsubQueue.Release(inSteam); }
        // the status bar's words: what to click (`why` goes to the log)
        string message = openFailed
            ? "The Steam app couldn't be opened. Start Steam and unsubscribe there, or sign in under Settings → Getting Workshop wallpapers."
            : queued == 1 ? "Click Unsubscribe on the page Steam opened, then Next."
            : $"Steam opens the {queued} wallpapers one at a time. Click Unsubscribe on each, then Next.";
        Console.WriteLine($"workshop: unsubscribe {string.Join(", ", inSteam)}: {why} — in the Steam to-do{(openFailed ? " (the Steam app couldn't be opened)" : "")}");
        return new DrainResult(queued, message);
    }

    /// Takes the items the user subscribed to again on Steam itself out of the unsubscribe queue's blocked list
    /// (WorkshopUnsubQueue.SubscribedAgain). Before every read of that list that decides what is a subscription: the
    /// auto-import's passes, the sidebar's state and a one-off's "is it subscribed".
    public static void UnblockSubscribedAgain(AppSettings settings)
    {
        System.Collections.Generic.List<string>? roots = null; // libraryfolders.vdf read once, and only with an id to ask about
        foreach (var id in WorkshopUnsubQueue.SubscribedAgain((id, since) => DownloadedSince(roots ??= WorkshopContentRoots(settings.WorkshopFolder), id, since)))
            Console.WriteLine($"workshop: {id}: subscribed again on Steam (its folder and files are new)");
    }

    // Has Steam downloaded the item anew since then? Its folder and every file in it are newer. A folder moved to another drive is
    // made anew too, but its files keep their write times when the move keeps them (a file manager, `mv`, `cp -a`), while a
    // download writes its own (seen in a real Workshop folder; whether Steam's own move keeps them isn't known). Files copied
    // without their times can't be told from a download and count as one: a wallpaper that comes back is seen and unsubscribed
    // once more, while a subscription taken for a leftover would stay out with no word, and a "Download without subscribing"
    // would end it. Not before its project.json is there: a copy under way sets a file's time only once it is whole. Guard: test-steam-signin.sh § 2b "…its folder moved to another drive"
    private static bool DownloadedSince(System.Collections.Generic.List<string> roots, string id, DateTime since)
    {
        foreach (var root in roots)
        {
            var dir = new DirectoryInfo(Path.Combine(root, id));
            try
            {
                if (dir.Exists && dir.CreationTimeUtc > since && File.Exists(Path.Combine(dir.FullName, "project.json"))
                    && dir.EnumerateFiles("*", new EnumerationOptions { RecurseSubdirectories = true, IgnoreInaccessible = false, AttributesToSkip = FileAttributes.ReparsePoint })
                        .All(f => f.LastWriteTimeUtc > since)) return true;
            }
            catch (Exception e) when (e is IOException or UnauthorizedAccessException) { } // being moved or removed: asked again with the next read
        }
        return false;
    }

    public static async Task<string?> ResolveVideoFileAsync(string workshopDir)
    {
        string projectJson = Path.Combine(workshopDir, "project.json");
        if (!File.Exists(projectJson)) return null;
        try
        {
            using var stream = File.OpenRead(projectJson);
            var doc = await JsonDocument.ParseAsync(stream);
            if (!doc.RootElement.TryGetProperty("file", out var f)) return null;
            var file = f.GetString();
            if (string.IsNullOrEmpty(file)) return null;
            var path = Path.Combine(workshopDir, file);
            return File.Exists(path) ? path : null;
        }
        catch { return null; }
    }

    // Parse Steam's libraryfolders.vdf to discover all Steam library roots (users with
    // games on multiple drives). Best-effort: returns roots whose path key we can extract.
    /// Every Steam library root (libraryfolders.vdf's paths) — SteamClientUgc looks for Valve's library in them.
    public static System.Collections.Generic.List<string> SteamLibraryRoots() => ReadSteamLibraryRoots();

    private static System.Collections.Generic.List<string> ReadSteamLibraryRoots()
    {
        var roots = new System.Collections.Generic.List<string>();
        string home = Environment.GetFolderPath(Environment.SpecialFolder.UserProfile);
        string[] vdfCandidates =
        [
            Path.Combine(home, ".local/share/Steam/steamapps/libraryfolders.vdf"),
            Path.Combine(home, ".steam/steam/steamapps/libraryfolders.vdf"),
            Path.Combine(home, ".var/app/com.valvesoftware.Steam/.local/share/Steam/steamapps/libraryfolders.vdf"),
            Path.Combine(home, "snap/steam/common/.local/share/Steam/steamapps/libraryfolders.vdf"),
        ];

        foreach (var vdf in vdfCandidates)
        {
            if (!File.Exists(vdf)) continue;
            try
            {
                foreach (var line in File.ReadLines(vdf))
                {
                    // Lines look like:  "path"   "/mnt/games/SteamLibrary"
                    var trimmed = line.TrimStart();
                    if (!trimmed.StartsWith("\"path\"", StringComparison.OrdinalIgnoreCase)) continue;
                    int firstQuote = trimmed.IndexOf('"', 6);
                    if (firstQuote < 0) continue;
                    int secondQuote = trimmed.IndexOf('"', firstQuote + 1);
                    if (secondQuote < 0) continue;
                    var path = trimmed.Substring(firstQuote + 1, secondQuote - firstQuote - 1)
                        .Replace("\\\\", "/");
                    // Steam writes absolute paths; another would name a folder under whatever directory this process runs in.
                    // Guard: scripts/test-library-facts.sh § 12
                    if (path.StartsWith('/')) roots.Add(path);
                }
            }
            catch { }
        }
        return roots;
    }

    private static bool IsWorkshopDirReady(string dir)
        => TryGetMediaPath(dir) is { } m && SafeLen(m) > 0;

    // The actual playable file in a workshop dir: scene.pkg for scenes, a preset's project.json (all a preset is: its values
    // and its base's id, .claude/rules/backend/library.md § Presets; ready once it parses as one), else the video named in
    // project.json's "file". Returns null until that file actually exists — Steam writes project.json
    // BEFORE the media finishes downloading, so checking project.json alone imports a partial file.
    private static string? TryGetMediaPath(string dir)
    {
        if (!Directory.Exists(dir)) return null;
        string scene = Path.Combine(dir, "scene.pkg");
        if (File.Exists(scene)) return scene;
        string pj = Path.Combine(dir, "project.json");
        if (!File.Exists(pj)) return null;
        if (Presets.Read(dir) != null) return pj;
        try
        {
            using var s = File.OpenRead(pj);
            var doc = JsonDocument.Parse(s);
            if (doc.RootElement.TryGetProperty("file", out var f))
            {
                var file = f.GetString();
                if (!string.IsNullOrEmpty(file))
                {
                    var p = Path.Combine(dir, file);
                    return File.Exists(p) ? p : null;
                }
            }
        }
        catch { }
        return null;
    }

    private static long SafeLen(string path) { try { return new FileInfo(path).Length; } catch { return -1; } }
}
