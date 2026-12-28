using System;
using System.Collections.Concurrent;
using System.Collections.Generic;
using System.Linq;
using System.Net;
using System.Net.Http;
using System.Text.Json;
using System.Threading;
using System.Threading.Tasks;
using Liascape.Helpers;
using Liascape.Models;
using Liascape.Services;

namespace Liascape.Scrapers;

// The Wallhaven Browse source: wallhaven.cc's public JSON API (https://wallhaven.cc/help/api; fixtures:
// scripts/test-fixtures/scrapers/wallhaven/), still pictures only. Keyless and SFW only: every search asks `purity=100`
// and no request ever carries an API key, so nothing sketchy or NSFW can come back (the API answers those 401 without a
// key). The latest list is a search sorted by `date_added`, Browse's Popular its `toplist`, a search by `relevance`; 24 a
// page; no tag filter in the UI. A card's facts are what a search answers (resolution, file size, the source link, the full picture), all the
// sidebar shows, so a look at one costs no call. A download asks for its detail (`/w/<id>`), which adds the uploader and
// the tags to the library item. The file is the full picture (`path`), which lands as it came, a still
// (LibraryService.StillName), with the large thumbnail as its card picture.
// Every API call goes through one limiter (Limit): Wallhaven allows 45 calls a minute.
public sealed class WallhavenSource() : WebSource("Wallhaven", LibraryStore.Wallhaven, "Wallhaven",
    new PageLinks("wallhaven.cc", Site, 2, First: "w")), IBrowseSource
{
    private const string Site = "https://wallhaven.cc";
    internal const string Api = Site + "/api/v1";

    public int PageSizeHint => 24;
    public bool SupportsPopular => true;
    // a link to one of its pages is a picture, named by its id as its card is
    public override string LinkMedia => "image";
    public override string LinkTitle(string pageUrl) => IdOf(pageUrl) is { } id ? TitleOf(id) : base.LinkTitle(pageUrl);

    // the limiter every Wallhaven API call takes a turn from (the selftest swaps in one on a fake clock)
    internal static CallWindow Limit = new(45, TimeSpan.FromMinutes(1), () => DateTime.UtcNow, Task.Delay);
    // the selftest's stand-in for the API: a URL → its status, body and Retry-After; null outside it
    internal static Func<string, (HttpStatusCode Status, string Body, TimeSpan? RetryAfter)>? Answer;

    // Browse's sort, set by every /browse (a /detail's ask leaves it): Newest its latest by `date_added`, Popular its
    // `toplist` over the period; a search is by `relevance` under either.
    // Guard: scraper-selftest "wallhaven popular · week: its toplist", "wallhaven popular, a search: by relevance"
    private BrowseSort _sort = new();
    public void Configure(SourceAsk ask) { if (ask.Browse) _sort = ask.Sort ?? new(); }

    public override Task<List<WallpaperResult>> GetLatestAsync(int page, CancellationToken ct = default) => ListAsync(_sort.Popular
        ? $"sorting=toplist&topRange={TopRange(_sort.Days)}&page={page}" : $"sorting=date_added&page={page}", ct);

    // the toplist's range nearest the period (the Workshop's trend periods: 1, 7, 30, 90, 180, 365 days)
    private static string TopRange(int days) => days switch
    {
        <= 1 => "1d", <= 3 => "3d", <= 7 => "1w", <= 30 => "1M", <= 90 => "3M", <= 180 => "6M", _ => "1y",
    };
    public override Task<List<WallpaperResult>> SearchAsync(string query, int page, CancellationToken ct = default) =>
        ListAsync($"q={Uri.EscapeDataString(query.Trim())}&sorting=relevance&page={page}", ct);

    // a search's page: every category, SFW only, newest or best match first
    private static async Task<List<WallpaperResult>> ListAsync(string ask, CancellationToken ct)
    {
        var json = await GetJsonAsync($"{Api}/search?{ask}&categories=111&purity=100&order=desc", ct);
        var cards = new List<WallpaperResult>();
        if (!json.TryGetProperty("data", out var data) || data.ValueKind != JsonValueKind.Array) return cards;
        foreach (var w in data.EnumerateArray())
        {
            // SFW was asked for; anything else is never shown
            if (Str(w, "purity") != "sfw" || Str(w, "id") is not { Length: > 0 } id || Str(w, "url") is not { Length: > 0 } url) continue;
            cards.Add(new WallpaperResult
            {
                Title = TitleOf(id),
                ThumbnailUrl = w.TryGetProperty("thumbs", out var t) ? Str(t, "large") ?? "" : "",
                PageUrl = url,
                Resolution = Str(w, "resolution"),
                FileSizeBytes = Long(w, "file_size"),
                Description = SourceLine(w),
                FileUrl = Str(w, "path") is { } path && IsFile(path) ? path : null,
                AddedAt = AddedOf(w),
            });
        }
        return cards;
    }

    // The sidebar's look: a Browse card already names its full picture and every fact the sidebar shows, so no call; a card
    // without it (one made from a link) asks the API like a download.
    // Guard: scraper-selftest "wallhaven sidebar look at a Browse card, no call"
    public override Task<WallpaperDetail> GetDetailAsync(WallpaperResult card)
    {
        if (card.FileUrl is not { } file || !IsFile(file) || IdOf(card.PageUrl) is not { } id) return GetDownloadDetailAsync(card);
        return Task.FromResult(new WallpaperDetail
        {
            Title = card.Title.Length > 0 ? card.Title : TitleOf(id),
            PreviewUrl = file,
            DownloadUrl = file,
            PageUrl = card.PageUrl,
            Resolution = card.Resolution,
            FileSizeBytes = card.FileSizeBytes,
            Description = card.Description,
        });
    }

    // a Wallhaven picture's own address (the card's FileUrl is posted back by the page, so only that host's files count)
    private static bool IsFile(string url) => url.StartsWith("https://w.wallhaven.cc/full/", StringComparison.Ordinal);

    // A download (and an import from a link): the detail from the API, its uploader and tags carried into the library item,
    // the file the API names (never the card's posted-back one).
    // Guard: scraper-selftest "wallhaven download: the uploader and tags, one call"
    public async Task<WallpaperDetail> GetDownloadDetailAsync(WallpaperResult card)
    {
        string id = IdOf(card.PageUrl) ?? throw new System.IO.InvalidDataException($"not a Wallhaven wallpaper's page: {card.PageUrl}");
        var w = await DetailJsonAsync(id);
        if (Str(w, "purity") != "sfw") throw new System.IO.InvalidDataException($"wallhaven {id} isn't SFW");
        string path = Str(w, "path") is { Length: > 0 } p ? p : throw new System.IO.InvalidDataException($"wallhaven {id} names no file");
        return new WallpaperDetail
        {
            Title = card.Title.Length > 0 ? card.Title : TitleOf(id),
            PreviewUrl = path,
            DownloadUrl = path,
            PageUrl = Str(w, "url") ?? card.PageUrl,
            Resolution = Str(w, "resolution"),
            FileSizeBytes = Long(w, "file_size"),
            AuthorName = w.TryGetProperty("uploader", out var u) && u.ValueKind == JsonValueKind.Object ? Str(u, "username") : null,
            Tags = w.TryGetProperty("tags", out var tags) && tags.ValueKind == JsonValueKind.Array
                ? tags.EnumerateArray().Select((t) => Str(t, "name")).OfType<string>().Where((n) => n.Length > 0).ToArray() : null,
            Description = SourceLine(w),
        };
    }

    // when it was uploaded: Browse's Newest merges the sources by it. The API answers `yyyy-MM-dd HH:mm:ss`, UTC.
    private static DateTime? AddedOf(JsonElement w) =>
        DateTime.TryParseExact(Str(w, "created_at"), "yyyy-MM-dd HH:mm:ss", System.Globalization.CultureInfo.InvariantCulture,
            System.Globalization.DateTimeStyles.AdjustToUniversal | System.Globalization.DateTimeStyles.AssumeUniversal, out var at) ? at : null;

    // Wallhaven names no wallpaper; its id does (the site's own file is wallhaven-<id>)
    private static string TitleOf(string id) => $"Wallhaven {id}";

    // the id in a wallpaper's page address, https://wallhaven.cc/w/<id>
    internal static string? IdOf(string pageUrl) =>
        Uri.TryCreate(pageUrl, UriKind.Absolute, out var u) && u.AbsolutePath.Split('/', StringSplitOptions.RemoveEmptyEntries) is ["w", var id]
            && id.Length is > 0 and <= 16 && id.All(char.IsAsciiLetterOrDigit) ? id : null;

    // where the picture comes from, when the uploader named it: shown with the description (no field of its own)
    private static string? SourceLine(JsonElement w) => Str(w, "source") is { Length: > 0 } s ? "Source: " + s : null;

    // One wallpaper's detail, kept 10 minutes: a download asked again soon (a retry, its link imported after a look at a card
    // made from it) is no second call against the limit
    private static readonly ConcurrentDictionary<string, (DateTime At, JsonElement Json)> Details = new();
    internal static void ForgetDetails() => Details.Clear(); // the selftest: each case asks afresh
    private static async Task<JsonElement> DetailJsonAsync(string id)
    {
        if (Details.TryGetValue(id, out var kept) && DateTime.UtcNow - kept.At < TimeSpan.FromMinutes(10)) return kept.Json;
        var json = await GetJsonAsync($"{Api}/w/{id}");
        var data = json.TryGetProperty("data", out var d) && d.ValueKind == JsonValueKind.Object ? d
            : throw new System.IO.InvalidDataException($"wallhaven {id}: no data");
        if (Details.Count > 256) Details.Clear();
        Details[id] = (DateTime.UtcNow, data);
        return data;
    }

    // An API call, after its turn from the limiter. A 429 (Wallhaven counted more than this app sent: another client on the
    // same address) is no failure: nothing more goes out until its Retry-After (else 10 s, doubling) has passed, the last
    // 429's too, then the call is asked again, up to 4 times; the fourth is the request's error, saying how long to wait. A
    // wait longer than a request should hang (MaxWait) is the request's error at once, and so is every call while it lasts,
    // one already waiting its turn included (CallWindow.TakeAsync): nothing is sent before it ends. Any other non-2xx
    // throws, which /browse and /detail report as the request's error. `ct`: the page that asked left, so a call still
    // waiting gives its turn to the next one and is never sent. Guard: scraper-selftest "left: a call waiting for Wallhaven's
    // window …"
    // Guard: scraper-selftest "wallhaven: a 429 …", "wallhaven: after the last 429, the next call waits", "wallhaven: a long
    // hold set while a call waits its turn is its wait error"
    internal static async Task<JsonElement> GetJsonAsync(string url, CancellationToken ct = default)
    {
        var pause = TimeSpan.FromSeconds(10);
        for (int attempt = 1; ; attempt++)
        {
            if (await Limit.TakeAsync(MaxWait, ct) is { } held) throw Waiting(held);
            var (status, body, retryAfter) = await SendAsync(url, ct);
            if (status == HttpStatusCode.TooManyRequests)
            {
                var wait = retryAfter ?? pause;
                Limit.Hold(wait);
                pause *= 2;
                if (wait > MaxWait || attempt == 4) throw Waiting(wait);
                continue;
            }
            if ((int)status is < 200 or > 299) throw new HttpRequestException($"Wallhaven answered {(int)status} {status}", null, status);
            using var doc = JsonDocument.Parse(body);
            return doc.RootElement.Clone();
        }
    }

    // the longest a request waits for Wallhaven's own pause before it gives up and says so
    private static readonly TimeSpan MaxWait = TimeSpan.FromMinutes(2);
    private static HttpRequestException Waiting(TimeSpan wait) =>
        new($"Wallhaven asked to wait: try again in {(wait < TimeSpan.FromMinutes(2) ? $"{Math.Ceiling(wait.TotalSeconds)} s" : $"{Math.Ceiling(wait.TotalMinutes)} min")}.",
            null, HttpStatusCode.TooManyRequests);

    private static async Task<(HttpStatusCode, string, TimeSpan?)> SendAsync(string url, CancellationToken ct)
    {
        if (Answer is { } fixture)
        {
            var (s, b, wait) = fixture(url);
            return (s, b, Usable(wait));
        }
        using var req = new HttpRequestMessage(HttpMethod.Get, url);
        req.Headers.TryAddWithoutValidation("User-Agent", HttpClientProvider.UserAgent);
        req.Headers.TryAddWithoutValidation("Accept", "application/json");
        using var resp = await HttpClientProvider.Client.SendAsync(req, ct);
        TimeSpan? after = resp.Headers.RetryAfter is { } ra ? ra.Delta ?? (ra.Date is { } at ? at - DateTimeOffset.UtcNow : null) : null;
        return (resp.StatusCode, await resp.Content.ReadAsStringAsync(ct), Usable(after));
    }

    // a Retry-After is kept whatever its length (GetJsonAsync decides between waiting and refusing); none, or one already
    // past, leaves the back-off
    private static TimeSpan? Usable(TimeSpan? after) => after is { } a && a > TimeSpan.Zero ? a : null;

    private static string? Str(JsonElement e, string name) =>
        e.ValueKind == JsonValueKind.Object && e.TryGetProperty(name, out var v) && v.ValueKind == JsonValueKind.String ? v.GetString() : null;

    private static long? Long(JsonElement e, string name) =>
        e.ValueKind == JsonValueKind.Object && e.TryGetProperty(name, out var v) && v.ValueKind == JsonValueKind.Number && v.TryGetInt64(out var n) ? n : null;
}

// A client-side call limit: at most `limit` calls in any `window` (a sliding window over the times they were sent), and
// none at all while a hold lasts (the server's own 429). A caller waits its turn in order; `now` and `delay` are the clock
// (a fake one in the selftest). Guard: scraper-selftest "wallhaven: the limiter …"
internal sealed class CallWindow(int limit, TimeSpan window, Func<DateTime> now, Func<TimeSpan, CancellationToken, Task> delay)
{
    private readonly Queue<DateTime> _sent = new();
    private readonly SemaphoreSlim _turn = new(1, 1);
    private DateTime _holdUntil = DateTime.MinValue;

    // A turn (null), or how long the hold has left when that is over `maxHold`, with no turn taken: a caller never waits out
    // a pause longer than it may hang, one set while it waited for the window included (looked at again after every wait).
    // The hold is looked at before the turn too: a caller behind another that waits for the window would otherwise stand
    // there up to a minute before its refusal. Guard: scraper-selftest "wallhaven: a long hold is refused before a caller
    // waits behind another's turn"
    public async Task<TimeSpan?> TakeAsync(TimeSpan maxHold, CancellationToken ct)
    {
        if (HoldLeft() is { } left && left > maxHold) return left;
        await _turn.WaitAsync(ct);
        try
        {
            while (true)
            {
                var t = now();
                DateTime hold;
                lock (_sent) hold = _holdUntil;
                if (t < hold)
                {
                    if (hold - t > maxHold) return hold - t;
                    await delay(hold - t, ct);
                    continue;
                }
                while (_sent.Count > 0 && t - _sent.Peek() >= window) _sent.Dequeue();
                if (_sent.Count < limit) { _sent.Enqueue(t); return null; }
                await delay(_sent.Peek() + window - t, ct);
            }
        }
        finally { _turn.Release(); }
    }

    private TimeSpan? HoldLeft()
    {
        DateTime hold;
        lock (_sent) hold = _holdUntil;
        var t = now();
        return t < hold ? hold - t : null;
    }

    // nothing goes out before `pause` from now (a hold already longer stays)
    public void Hold(TimeSpan pause)
    {
        var until = now() + pause;
        lock (_sent) if (until > _holdUntil) _holdUntil = until;
    }
}
