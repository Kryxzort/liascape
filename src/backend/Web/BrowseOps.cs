using System;
using System.Collections.Generic;
using System.Linq;
using System.Text.Json;
using System.Text.Json.Serialization;
using System.Threading;
using System.Threading.Tasks;
using Liascape.Helpers;
using Liascape.Models;
using Liascape.Services;
using Microsoft.AspNetCore.Http;

namespace Liascape.Web;

// Browse's pages, one source's (/browse) or every ticked source's at once (/browse/many). Both ask a source the same way,
// through IBrowseSource (Configure, then PageAsync), so a source's own limits hold whichever way it is asked: Wallhaven's
// limiter, SteamGate's spacing and cooldown for the Workshop's page fallback.
public static class BrowseOps
{
    private static readonly JsonSerializerOptions Json = new(JsonSerializerDefaults.Web);

    // One source's page under this ask. `ct` = the request's RequestAborted: a page that was left ends in
    // OperationCanceledException whatever its source threw on the way out, never a failure of the source.
    // Guard: scripts/test-browse-stream.sh § left
    public static async Task<List<WallpaperResult>> PageAsync(IBrowseSource p, SourceAsk ask, int page, string? query, CancellationToken ct)
    {
        p.Configure(ask);
        try { return await p.PageAsync(page <= 0 ? 1 : page, query, ct); }
        catch (Exception) when (ct.IsCancellationRequested) { throw new OperationCanceledException(ct); }
    }

    // API: POST /browse/many {asks: [{source, page}], query, filter, list, sort} answers NDJSON, one line per source the
    // moment its page is in: {source, page, items} or {source, page, error[, status: 429, cooldownMs]} (Steam's cooldown,
    // SteamGate). A slow source never holds a fast one's line back, and one Chromium connection carries every source's
    // page: six parallel /browse calls would take all six of the page's connections to the API behind slow scrapes and
    // queue every other call (app/ui/src/store/browseMerge.ts reads it). Each source is asked once: a source named twice,
    // an unknown one or no ask at all is a 400 before anything is asked. A page that leaves (a new tick, a search,
    // Refresh) stops every source still on its way (IBrowseSource.PageAsync's `ct`), as a /browse left behind does.
    // Guard: scripts/test-browse-stream.sh
    public static async Task ManyAsync(HttpContext ctx, ManyReq r)
    {
        var asks = r.Asks ?? [];
        if (asks.Count == 0 || asks.Any((a) => a is null || BrowseSources.At(a.Source) == null) || asks.Select((a) => a.Source).Distinct().Count() != asks.Count)
        {
            ctx.Response.StatusCode = 400;
            await ctx.Response.WriteAsync("asks: each a known source, once");
            return;
        }
        var settings = SettingsService.Load();
        var ask = new SourceAsk(settings, r.Filter, r.List, Sort: r.Sort);
        var ct = ctx.RequestAborted;
        var pending = asks.Select((a) => OneAsync(BrowseSources.At(a.Source)!, ask, a, r.Query, ct)).ToList();
        ctx.Response.ContentType = "application/x-ndjson";
        ctx.Response.Headers.CacheControl = "no-store";
        try
        {
            await ctx.Response.StartAsync(ct);
            while (pending.Count > 0)
            {
                var done = await Task.WhenAny(pending);
                pending.Remove(done);
                await ctx.Response.WriteAsync(JsonSerializer.Serialize(await done, Json) + "\n", ct);
                await ctx.Response.Body.FlushAsync(ct);
            }
        }
        catch (OperationCanceledException) { /* the page left: every source's fetch stops with it */ }
    }

    private static async Task<ManyLine> OneAsync(IBrowseSource p, SourceAsk ask, ManyAsk a, string? query, CancellationToken ct)
    {
        int page = a.Page <= 0 ? 1 : a.Page;
        try { return new ManyLine(a.Source, page, Items: await PageAsync(p, ask, page, query, ct)); }
        catch (OperationCanceledException) when (ct.IsCancellationRequested) { throw; } // left: no line, nothing logged
        catch (SteamCooldownException e) { return new ManyLine(a.Source, page, Error: e.Message, Status: 429, CooldownMs: (long)Math.Ceiling(Math.Max(0, e.Remaining.TotalMilliseconds))); }
        catch (Exception e) { Console.WriteLine($"browse: {p.Name} page {page} failed ({e.GetType().Name}: {e.Message})"); return new ManyLine(a.Source, page, Error: e.Message); }
    }

    [ApiShape] public record ManyAsk(int Source, int Page);
    [ApiShape] public record ManyReq(List<ManyAsk>? Asks, string? Query, WorkshopFilter? Filter, WorkshopList? List = null, BrowseSort? Sort = null);
    // one line of the stream: a page's items or its error, the other left out
    [ApiShape] public record ManyLine(int Source, int Page,
        [property: JsonIgnore(Condition = JsonIgnoreCondition.WhenWritingNull)] List<WallpaperResult>? Items = null,
        [property: JsonIgnore(Condition = JsonIgnoreCondition.WhenWritingNull)] string? Error = null,
        [property: JsonIgnore(Condition = JsonIgnoreCondition.WhenWritingNull)] int? Status = null,
        [property: JsonIgnore(Condition = JsonIgnoreCondition.WhenWritingNull)] long? CooldownMs = null);
}
