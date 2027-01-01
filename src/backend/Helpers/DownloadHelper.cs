using System;
using System.Collections.Generic;
using System.IO;
using System.Linq;
using System.Net.Http;
using System.Threading;
using System.Threading.Tasks;
using Liascape.Models;

namespace Liascape.Helpers;

// What a download makes of a wallpaper Browse found (AppOps.DownloadAsync: POST /download, a preset's base scene).
// Guard: liascape-backend scraper-selftest "download: …" cases, scripts/test-steam-signin.sh
public static class DownloadHelper
{
    // One download of a detail. `SourceId` is what the index keeps as the item's source (a web item's page: "already in your
    // library"). `Library` is the web source's library folder (LibraryStore.MotionBgs, …); null = imported/.
    public sealed record Request(WallpaperDetail Detail, string? SourceId)
    {
        public string? ThumbnailUrl { get; init; }
        public string? AnimatedUrl { get; init; }
        public string? Library { get; init; }
        // "Copy files instead of linking": a file on this PC is copied, not linked
        public bool CopyLocalFiles { get; init; }
        // "Download without subscribing": a Workshop item becomes the library's own workshop/<id> copy even from the
        // Wallpaper Engine folder (Steam's folder of a one-off isn't a subscription and goes away)
        public bool OwnCopy { get; init; }
    }

    private static readonly string[] VideoExts = [".mp4", ".webm", ".mov", ".mkv", ".avi"];
    private static readonly string[] AnimatedExts = [".gif", ".webp", ".apng"];
    private static readonly object KeyGate = new();

    public static Task<LibraryItem> DownloadAsync(Request r, IProgress<double>? progress, CancellationToken ct) =>
        r.Detail.WorkshopId is { Length: > 0 } id ? Task.FromResult(FromWorkshopFolder(r, id, progress)) : FetchAsync(r, progress, ct);

    // A Workshop item already on disk (the Wallpaper Engine folder, or the folder Steam just filled): DownloadUrl is a
    // scene's folder or a video's file in it. Inside the Wallpaper Engine folder it stays Steam's — local/<id>, a link to
    // it — unless OwnCopy; anywhere else it becomes the library's own copy, workshop/<id>. An item already there is kept.
    // Inside means by real paths: Steam reports an item's real folder while the setting may name it through a symlink, and
    // compared as text that "outside" would make a second, owned copy of the whole item.
    private static LibraryItem FromWorkshopFolder(Request r, string id, IProgress<double>? progress)
    {
        var d = r.Detail;
        string? folder = d.IsScene ? (Directory.Exists(d.DownloadUrl) ? d.DownloadUrl : null) : VideoFolder(d.DownloadUrl, id);
        if (folder == null || !Directory.Exists(folder)) throw new DirectoryNotFoundException($"the Workshop item's folder isn't there ({d.DownloadUrl})");
        string weFolder = SettingsService.Load().WorkshopFolder;
        // a link left from a Steam library that moved, or from an earlier subscription, holds the name (File.Exists): it follows
        // first. One to this very folder is the item, though the setting may still name the library Steam left: a copy beside it
        // would be a second one. Guard: scripts/test-library-facts.sh § 12
        if (!r.OwnCopy) LibraryService.FollowMovedLinks(weFolder, id);
        string linked = Path.Combine(LibraryStore.SourceDir(LibraryStore.Local), id);
        bool steams = !r.OwnCopy && ((weFolder.Length > 0 && Within(RealPath(folder), RealPath(weFolder)))
            || (LibraryService.IsSymlink(linked) && RealPath(linked) == RealPath(folder)));
        string source = steams ? LibraryStore.Local : LibraryStore.Workshop;
        string item = Path.Combine(Directory.CreateDirectory(LibraryStore.SourceDir(source)).FullName, id);
        bool made = false;
        if (!Directory.Exists(item) && !File.Exists(item))
        {
            try
            {
                if (steams) File.CreateSymbolicLink(item, folder);
                else CopyIn(folder, item);
                made = true;
            }
            // another download of the same item made it meanwhile (a preset's base fetch beside the user's own): that one stands
            catch (IOException) when (Directory.Exists(item) || File.Exists(item)) { }
        }
        try { Record(source, id, d, sourceUrl: null, linkedTo: made && steams ? folder : null); }
        // only what this download made: an item that was there, or that another download of it recorded meanwhile, stays
        catch when (made && !LibraryStore.LoadIndex(source).ContainsKey(id)) { LibraryService.TryDeleteDir(item); throw; }
        progress?.Report(1.0);
        string? still = FirstThere(item, "preview.jpg", "preview.png"), moving = FirstThere(item, "preview.gif", "preview.webp");
        if (d.IsScene) return Item(d, r.SourceId, item, still, moving, copiedScene: steams ? null : item);
        string media = Path.Combine(item, Path.GetRelativePath(folder, d.DownloadUrl));
        if (!File.Exists(media)) media = Directory.EnumerateFiles(item).FirstOrDefault(IsVideo) ?? media;
        return Item(d, r.SourceId, media, still, moving);
    }

    // A Workshop video's item folder: the one named by its id above the file, which project.json may name in a sub-folder; with
    // none of that name, the file's own. Guard: scripts/test-item-actions.sh § sub-folder
    private static string? VideoFolder(string file, string id)
    {
        string? parent = Path.GetDirectoryName(file);
        for (var dir = parent; !string.IsNullOrEmpty(dir); dir = Path.GetDirectoryName(dir))
            if (Path.GetFileName(dir) == id) return dir;
        return parent;
    }

    // The library's own copy of a Workshop folder, made in the library's trash and moved in whole:
    // a copy cut short never stands as the item, which every later download of it would keep
    private static void CopyIn(string folder, string item)
    {
        string stage = LibraryService.CopyToTrash(folder);
        try { Directory.Move(stage, item); }
        catch
        {
            LibraryService.TryDeleteDir(stage);
            throw;
        }
    }

    // A web source's file (fetched with its Referer) or a file on this PC (linked, or copied) → <library>/<title>/<title>.<ext>
    // (a picture: <title>.still.<ext>, LibraryService.StillName)
    // with its thumbnail and its animated preview beside it; a title already taken there gets " (n)". All of it is fetched into
    // a folder of its own in the library's trash and only then given the item's folder: a listing takes any video there for a
    // wallpaper, half of one too. A download that fails leaves nothing; one the app died in leaves only that staging folder,
    // which the next start clears (ImportService.LeftStages).
    // Guard: scripts/test-item-actions.sh § browse download
    private static async Task<LibraryItem> FetchAsync(Request r, IProgress<double>? progress, CancellationToken ct)
    {
        var d = r.Detail;
        string source = r.Library ?? LibraryStore.Imported;
        // each staged file's name is this and what follows the key in its own
        const string staged = "file";
        string stage = Directory.CreateDirectory(Path.Combine(LibraryService.TrashPath, $"download-{Guid.NewGuid():N}")).FullName;
        try
        {
            // a still (a picture, Wallhaven's) lands as it came under a still's name, apart from its <key>.jpg thumbnail
            // Guard: scraper-selftest "download: a still …"
            string ext = UrlExt(d.DownloadUrl);
            bool picture = ImportService.ImageExtensions.Contains(ext);
            string media = Path.Combine(stage, picture ? LibraryService.StillName(staged, ext) : staged + (VideoExts.Contains(ext) ? ext : ".mp4"));
            await BringAsync(d.DownloadUrl, media, r.CopyLocalFiles, d.Referrer, progress, ct);
            string? still = await AssetAsync(r.ThumbnailUrl, stage, staged, ".jpg", r.CopyLocalFiles, ct);
            // a picture with no thumbnail (an import from a link brings no address, or the thumbnail's fetch failed) gets its
            // card picture from itself, as a file import makes one; one ffmpeg can't read stays without, never a failed download.
            // Guard: scraper-selftest "download: a still with no thumbnail address, its card picture from the picture"
            if (still == null && picture)
            {
                string made = Path.Combine(stage, staged + ".jpg");
                await ImportService.ThumbnailAsync(media, made, picture: true);
                if (File.Exists(made)) still = made;
            }
            // only an animated format is the animated preview; a still there is none (the card plays the video instead)
            string? moving = AnimatedExts.Contains(UrlExt(r.AnimatedUrl)) ? await AssetAsync(r.AnimatedUrl, stage, staged, null, r.CopyLocalFiles, ct) : null;
            ct.ThrowIfCancellationRequested();

            string key, folder;
            lock (KeyGate)
            {
                string dir = LibraryStore.SourceDir(source);
                // a title that leaves no name would make the key "" and the item's folder the library folder itself
                Directory.CreateDirectory(dir);
                // made, not looked for first: a folder import may link the user's own folder under that name at any moment (index.json
                // is the library's own file, there or not yet)
                key = Enumerable.Range(0, int.MaxValue).Select((n) => LibraryService.ItemName(d.Title, "wallpaper", n))
                    .First((k) => k != "index.json" && LibraryService.MakeNewDir(Path.Combine(dir, k)));
                folder = Path.Combine(dir, key);
                string? Land(string? from)
                {
                    if (from == null) return null;
                    string to = Path.Combine(folder, key + Path.GetFileName(from)[staged.Length..]);
                    File.Move(from, to);
                    return to;
                }
                // the media first: imported/ takes a lone <key>.gif for the wallpaper itself
                try { media = Land(media)!; still = Land(still); moving = Land(moving); }
                catch { LibraryService.DropNewDir(folder); throw; }
            }
            try { Record(source, key, d, sourceUrl: r.SourceId); }
            catch { LibraryService.DropNewDir(folder); throw; }
            return Item(d, r.SourceId, media, still, moving);
        }
        finally { LibraryService.TryDeleteDir(stage); }
    }

    // `from` (a URL, or a file on this PC) → `to`. A local file is linked unless `copy`; a URL is fetched with the shared
    // client and the Firefox User-Agent (.claude/rules/backend/sources-steam.md § Scrapers), `referer` when the site needs it.
    private static async Task BringAsync(string from, string to, bool copy, string? referer, IProgress<double>? progress, CancellationToken ct)
    {
        if (File.Exists(from))
        {
            if (copy) await Task.Run(() => File.Copy(from, to), ct);
            else File.CreateSymbolicLink(to, from);
            progress?.Report(1.0);
            return;
        }
        using var ask = new HttpRequestMessage(HttpMethod.Get, from);
        ask.Headers.UserAgent.ParseAdd(HttpClientProvider.UserAgent);
        if (!string.IsNullOrEmpty(referer)) ask.Headers.Referrer = new Uri(referer);
        // headers first: the body streams into the file as it arrives, never held whole in memory
        using var answer = await HttpClientProvider.Client.SendAsync(ask, HttpCompletionOption.ResponseHeadersRead, ct);
        answer.EnsureSuccessStatusCode();
        await using (var file = new ProgressStream(new FileStream(to, FileMode.CreateNew, FileAccess.Write, FileShare.None, 1 << 16, useAsync: true),
            answer.Content.Headers.ContentLength, progress))
            await CopyBodyAsync(answer, file, ct);
        if (NoFile(answer, to) is { } why) throw new LinkRefused(why);
    }

    // Why a 2xx answer isn't the file it was asked for, null when it may be one: a site answers a file it no longer has, or won't
    // give, with a page (its home page, a notice) and no error status. Only what is surely no media is refused, never a container
    // the first bytes don't tell (mpv plays more than HeadIsMedia knows).
    // Guard: scripts/test-item-actions.sh § browse download "a page instead of the video"
    private static string? NoFile(HttpResponseMessage answer, string file)
    {
        if (new FileInfo(file).Length == 0) return "The site sent an empty file.";
        if (Liascape.Web.ApiSecurity.HeadIsMedia(file, picture: false) || Liascape.Web.ApiSecurity.HeadIsMedia(file, picture: true)) return null;
        string type = answer.Content.Headers.ContentType?.MediaType?.ToLowerInvariant() ?? "";
        bool text = type.StartsWith("text/", StringComparison.Ordinal) || type is "application/xhtml+xml" or "application/xml" or "application/json"
            || Liascape.Web.ApiSecurity.ReadHead(file, 512) is { } head && System.Text.Encoding.UTF8.GetString(head).TrimStart('\uFEFF', ' ', '\t', '\r', '\n').StartsWith('<');
        return text ? "The site sent a web page, not the wallpaper's file." : null;
    }

    // An answer's body into `file`. A server that sends nothing for Stall is given up on: a network that goes away mid-body
    // (Wi-Fi lost, a VPN down) ends no connection, and HttpClient's own timeout is over once the headers are in, so the read
    // would wait for ever. LIASCAPE_DOWNLOAD_STALL_MS shortens it for the hermetic test.
    // Guard: scripts/test-item-actions.sh § browse download "the site sends no more"
    private static readonly TimeSpan Stall = TimeSpan.FromMilliseconds(
        int.TryParse(Environment.GetEnvironmentVariable("LIASCAPE_DOWNLOAD_STALL_MS"), out var ms) && ms is >= 100 and <= 60_000 ? ms : 60_000);
    private static async Task CopyBodyAsync(HttpResponseMessage answer, Stream file, CancellationToken ct)
    {
        await using var body = await answer.Content.ReadAsStreamAsync(ct);
        var buf = new byte[1 << 16];
        using var stall = CancellationTokenSource.CreateLinkedTokenSource(ct);
        while (true)
        {
            stall.CancelAfter(Stall);
            int n;
            try { n = await body.ReadAsync(buf, stall.Token); }
            catch (OperationCanceledException) when (!ct.IsCancellationRequested) { throw new LinkRefused("The server stopped sending the file."); }
            if (n == 0) return;
            stall.CancelAfter(Timeout.InfiniteTimeSpan); // a slow disk is no silent server
            await file.WriteAsync(buf.AsMemory(0, n), ct);
        }
    }

    // ---- an import from a link (Web/LinkImportOps.cs) ---------------------------------------------------------------------
    // Not BringAsync's client: a pasted address is anyone's, so it goes out like the image proxy's (.claude/rules/backend/api.md
    // § Security): public addresses only, checked up front and again at every connect (DNS rebinding); every redirect
    // followed here, http(s) only (never file: or another scheme), at most MaxRedirects; the file capped at
    // LinkImport.MaxBytes. Guard: scripts/test-item-actions.sh § link
    public sealed class LinkRefused(string why) : Exception(why);
    private const int MaxRedirects = 5;
    private static readonly TimeSpan LinkAnswerWait = TimeSpan.FromSeconds(30);
    private static HttpClient? _linkHttp;
    private static HttpClient LinkHttp => _linkHttp ??= Liascape.Web.ApiSecurity.PublicOnlyHttp(Timeout.InfiniteTimeSpan, redirects: false,
        loopbackToo: LinkImport.LoopbackForTests);

    // `url`'s answer once its redirects are followed: a 2xx with its headers read, the body still to read (SaveLinkAsync) or drop.
    // A refusal, a server that doesn't answer and an error status throw LinkRefused with the words the dialog shows.
    public static async Task<HttpResponseMessage> OpenLinkAsync(string url, CancellationToken ct)
    {
        var at = new Uri(url);
        for (int hop = 0; ; hop++)
        {
            if (at.Scheme is not ("http" or "https")) throw new LinkRefused($"The link leads on to a {at.Scheme}: address, which isn't fetched.");
            // a redirect is held to what a pasted link is (LinkImport.Map): never an address carrying a user name or password
            if (at.UserInfo.Length > 0) throw new LinkRefused(LinkImport.WithCredentials);
            if (await Liascape.Web.ApiSecurity.CheckPublicUrl(at.AbsoluteUri, ct, LinkImport.LoopbackForTests) != null)
                throw new LinkRefused($"The link leads to {at.Host}, which is this computer or your own network: only public addresses are fetched.");
            var ask = new HttpRequestMessage(HttpMethod.Get, at);
            ask.Headers.UserAgent.ParseAdd(HttpClientProvider.UserAgent);
            HttpResponseMessage answer;
            using (var wait = CancellationTokenSource.CreateLinkedTokenSource(ct))
            {
                wait.CancelAfter(LinkAnswerWait);
                try { answer = await LinkHttp.SendAsync(ask, HttpCompletionOption.ResponseHeadersRead, wait.Token); }
                catch (OperationCanceledException) when (!ct.IsCancellationRequested) { throw new LinkRefused($"{at.Host} didn't answer."); }
                catch (HttpRequestException e) when (!ct.IsCancellationRequested) { throw new LinkRefused($"{at.Host} couldn't be reached ({e.Message})."); }
            }
            int code = (int)answer.StatusCode;
            if (code is >= 300 and < 400 && answer.Headers.Location is { } to)
            {
                answer.Dispose();
                if (hop >= MaxRedirects) throw new LinkRefused("The link redirects too many times.");
                at = to.IsAbsoluteUri ? to : new Uri(at, to);
                continue;
            }
            if (!answer.IsSuccessStatusCode)
            {
                string reason = answer.ReasonPhrase is { Length: > 0 } r ? $" ({r})" : "";
                answer.Dispose();
                throw new LinkRefused($"The server answered {code}{reason}.");
            }
            return answer;
        }
    }

    // The answer's body → `to` (a new file), at most LinkImport.MaxBytes; a refusal or a failure leaves no file.
    public static async Task SaveLinkAsync(HttpResponseMessage answer, string to, IProgress<double>? progress, CancellationToken ct)
    {
        long max = LinkImport.MaxBytes;
        long? length = answer.Content.Headers.ContentLength;
        string tooBig = $"It's bigger than {Size(max)}, the most an import from a link fetches.";
        if (length > max) throw new LinkRefused(tooBig);
        try
        {
            await using var file = new ProgressStream(new FileStream(to, FileMode.CreateNew, FileAccess.Write, FileShare.None, 1 << 16, useAsync: true),
                length, progress, max);
            await CopyBodyAsync(answer, file, ct);
        }
        catch (ProgressStream.TooLarge) { TryDelete(to); throw new LinkRefused(tooBig); }
        catch { TryDelete(to); throw; }
    }

    private static string Size(long bytes) => bytes >= 1L << 30 ? $"{bytes / (double)(1L << 30):0.#} GB" : bytes >= 1L << 20 ? $"{bytes / (double)(1L << 20):0.#} MB" : $"{bytes} bytes";

    private static void TryDelete(string path) { try { File.Delete(path); } catch { } }

    // A picture beside the media as <key><its extension> (`fallbackExt` when the URL has none); null when there is none or it
    // couldn't be had (the card does without it)
    private static async Task<string?> AssetAsync(string? url, string folder, string key, string? fallbackExt, bool copy, CancellationToken ct)
    {
        if (string.IsNullOrEmpty(url)) return null;
        string ext = Path.GetExtension(Uri.TryCreate(url, UriKind.Absolute, out var u) ? u.AbsolutePath : url);
        // longer than any picture's: not an extension, and no room for it after a long title (LibraryService.ItemName)
        if (ext.Length is 0 or > 5) ext = fallbackExt ?? "";
        string to = Path.Combine(folder, key + ext);
        try
        {
            await BringAsync(url, to, copy, referer: null, progress: null, ct);
            return to;
        }
        catch (OperationCanceledException) { throw; }
        catch { return null; }
    }

    // The item's index entry: everything the detail knows. One that can't be written (a full disk, an index that can't be read)
    // fails the download, whose caller takes back what it made, as an import's does (ImportService.AdmitAsync): without its
    // page the item isn't known as in the library, and downloading it again would add a second one.
    // Guard: scripts/test-item-actions.sh § browse download, § workshop copy "an index that can't be read"
    private static void Record(string source, string key, WallpaperDetail d, string? sourceUrl, string? linkedTo = null)
    {
        LibraryStore.UpdateIndex(source, (index) =>
        {
            var m = index.GetValueOrDefault(key) ?? new LibMeta();
            m.Title = d.Title;
            m.IsScene = d.IsScene;
            m.WorkshopId = d.WorkshopId;
            if (linkedTo != null) m.LinkedTo = linkedTo;
            m.SourceUrl = sourceUrl;
            m.PageUrl = d.PageUrl;
            m.Resolution = d.Resolution;
            m.AgeRating = d.AgeRating;
            m.YoutubeUrl = d.YoutubeUrl;
            m.AuthorName = d.AuthorName;
            m.Description = d.Description;
            m.FileSizeBytes = d.FileSizeBytes;
            m.Subscriptions = d.Subscriptions;
            m.Favorites = d.Favorites;
            m.Tags = d.Tags;
            index[key] = m;
            return true;
        }, out bool written);
        if (written) return;
        Console.WriteLine($"download: {source}/{key} couldn't be written to the library's index");
        throw new LinkRefused("It couldn't be written to the library's index, so it wasn't added. The disk may be full.");
    }

    private static LibraryItem Item(WallpaperDetail d, string? sourceId, string path, string? still, string? moving, string? copiedScene = null) => new()
    {
        Title = d.Title,
        VideoPath = path,
        ThumbnailPath = still,
        AnimatedThumbnailPath = moving,
        SourceId = sourceId,
        IsScene = d.IsScene,
        WorkshopId = d.WorkshopId,
        CopiedSceneDir = copiedScene,
        AddedAt = DateTime.Now,
        PageUrl = d.PageUrl,
        Resolution = d.Resolution,
        AgeRating = d.AgeRating,
        YoutubeUrl = d.YoutubeUrl,
        AuthorName = d.AuthorName,
        Description = d.Description,
        FileSizeBytes = d.FileSizeBytes,
        Subscriptions = d.Subscriptions,
        Favorites = d.Favorites,
        Tags = d.Tags,
    };

    private static bool IsVideo(string path) => VideoExts.Contains(Path.GetExtension(path).ToLowerInvariant());

    private static string UrlExt(string? url) => string.IsNullOrEmpty(url) ? ""
        : Path.GetExtension(Uri.TryCreate(url, UriKind.Absolute, out var u) ? u.AbsolutePath : url).ToLowerInvariant();

    private static string? FirstThere(string folder, params string[] names) =>
        names.Select((n) => Path.Combine(folder, n)).FirstOrDefault(File.Exists);

    // `path` is `folder` or inside it, by whole names (…/4319600 is not inside …/431960)
    private static bool Within(string path, string folder)
    {
        folder = Path.TrimEndingDirectorySeparator(folder);
        return path == folder || path.StartsWith(folder + Path.DirectorySeparatorChar, StringComparison.Ordinal);
    }

    // realpath(3): every link on the way resolved, its target's own links too (at most 40 hops, as the kernel allows); a
    // name that isn't there, or can't be read, is kept as written
    internal static string RealPath(string path)
    {
        string at = Path.DirectorySeparatorChar.ToString();
        int hops = 0;
        foreach (var name in Path.GetFullPath(path).Split(Path.DirectorySeparatorChar, StringSplitOptions.RemoveEmptyEntries))
        {
            string next = Path.Combine(at, name);
            FileSystemInfo? target = null;
            try { target = new FileInfo(next).ResolveLinkTarget(returnFinalTarget: true); } catch { }
            at = target != null && hops++ < 40 ? Path.GetFullPath(target.FullName) : next;
        }
        return Path.TrimEndingDirectorySeparator(at);
    }
}
