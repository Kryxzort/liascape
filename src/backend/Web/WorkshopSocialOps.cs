using System;
using System.Collections.Concurrent;
using System.Collections.Generic;
using System.Linq;
using System.Net.Http;
using System.Threading;
using System.Threading.Tasks;
using Liascape.Helpers;
using Microsoft.AspNetCore.Http;

namespace Liascape.Web;

// The Workshop community pieces of the Browse and Library sidebars — the creator (name + avatar), the favourite toggle, the
// comment thread, the item's current counts, a preset's base — behind thin endpoints (ServerHost): the calls are Helpers/SteamCommunity.cs'.
// Reading works signed out; favouriting and posting need the sign-in (403 {error, signIn: true}, the UI's "Sign in to …").
// Steam's cooldown → 429 (the error middleware), Steam unreachable or refusing → 502 {error}: the sidebar shows a quiet line,
// never a crash.
public static class WorkshopSocialOps
{
    // what these endpoints answer (each one's meaning at its method below)
    [ApiShape] public sealed record CountsAnswer(long Subscriptions, long Favorites);
    [ApiShape] public sealed record DetailsAnswer(List<Models.WallpaperResult> Items);
    // signed out: this alone, none of FavoritesAnswer's other fields
    [ApiShape] public sealed record SignedOutAnswer(bool SignedIn);
    [ApiShape] public sealed record FavoritesAnswer(bool SignedIn, long Version, WorkshopFavorites.Progress? Loading, string? Error, List<Models.WallpaperResult> Items);
    [ApiShape] public sealed record BaseAnswer(string BaseId, string? Title, string? Kind, string? LibraryPath);
    [ApiShape] public sealed record PresetsAnswer(uint Total, List<Models.WallpaperResult> Items);
    [ApiShape] public sealed record FavoriteAnswer(bool SignedIn, bool? Favorited);
    [ApiShape] public sealed record FavoriteSetAnswer(bool Favorited);
    [ApiShape] public sealed record CommentsAnswer(bool SignedIn, string Owner, int Total, int Start, List<SteamCommunity.Comment> Comments);

    // an item's creator for this run (the comment thread is addressed by it; an item never changes creator)
    static readonly ConcurrentDictionary<string, string> _owners = new();
    // An item's details from Steam's client protocol (its creator, its counts) — one GetDetails per item however many asks
    // land together (the Library sidebar asks for the creator and the counts at once), kept DetailsFreshFor: the counts are
    // "current", and Steam's servers aren't the rate-limited community site, so a reopened sidebar a while later asks again.
    // A failed ask is dropped at once (asked again next time; SteamAnonymous waits out its own retry gap).
    // Guard: scripts/test-workshop-social.sh § counts, § 5 (a preset's base)
    static readonly TimeSpan DetailsFreshFor = TimeSpan.FromMinutes(15);
    // Lazy: ConcurrentDictionary may run a value factory on two racing threads (keeping one result); only the stored entry's
    // ask is ever started
    static readonly ConcurrentDictionary<ulong, (DateTime At, Lazy<Task<SteamWorkshopDetails.Details?>> Task)> _details = new();

    static async Task<SteamWorkshopDetails.Details?> DetailsAsync(ulong id, CancellationToken ct)
    {
        var now = DateTime.UtcNow;
        var e = _details.AddOrUpdate(id, (_) => (now, new(() => Ask(id))), (_, old) => now - old.At < DetailsFreshFor ? old : (now, new(() => Ask(id))));
        // the ask itself isn't the request's: a closed sidebar mustn't cancel the answer another one is waiting for
        var d = await e.Task.Value.WaitAsync(ct).ConfigureAwait(false);
        if (d == null) _details.TryRemove(new(id, e));
        return d;
    }

    static async Task<SteamWorkshopDetails.Details?> Ask(ulong id)
    {
        var got = await SteamWorkshopDetails.GetDetailsAsync([id]).ConfigureAwait(false);
        // Steam answered and has no such public item: a real answer (kept); unreachable: null (not kept)
        if (got == null) return null;
        if (!got.TryGetValue(id, out var d)) return new SteamWorkshopDetails.Details(false, null, []);
        // an opened Library sidebar's fresh counts update the cached copy a local sort of a list reads
        // Guard: scripts/test-workshop-social.sh § 6 "a Library sidebar's counts refresh the cached copy"
        if (d.Found && d.File is { } f) WorkshopDetailsCache.Refresh(f with { Id = id.ToString() });
        return d;
    }

    static IResult Fail(Exception e) => e switch
    {
        SteamCommunity.SignInRequiredException => Results.Json(new ErrorAnswer(e.Message, SignIn: true), statusCode: 403),
        ArgumentException => Results.Json(new { error = e.Message }, statusCode: 400),
        SteamCooldownException cd => Results.Json(cd.Body, statusCode: 429),
        HttpRequestException or TaskCanceledException => Results.Json(new { error = "Couldn't reach Steam" }, statusCode: 502),
        _ => Results.Json(new { error = e.Message }, statusCode: 502),
    };

    // The item's creator: the caller's (a Workshop result carries it), else asked of Steam's client protocol once per run.
    static async Task<string?> OwnerAsync(string workshopId, string? hint, CancellationToken ct)
    {
        if (SteamCommunity.ValidSteamId(hint)) return _owners[workshopId] = hint!;
        if (_owners.TryGetValue(workshopId, out var o)) return o;
        if (!ulong.TryParse(workshopId, out var n)) return null;
        if (await DetailsAsync(n, ct).ConfigureAwait(false) is not { Found: true, Creator: > 0 } d) return null;
        return _owners[workshopId] = d.Creator.ToString();
    }

    /// GET /workshop/counts?id= → {subscriptions, favorites}: Steam's current counts (the Library sidebar's stat pills; a Browse
    /// result carries its own). 404 = Steam has no public item with that id; 502 = Steam's servers couldn't be asked.
    public static async Task<IResult> CountsAsync(string? id, CancellationToken ct)
    {
        if (!WorkshopSubOps.ValidId(id) || !ulong.TryParse(id, out var n)) return Results.BadRequest(new { error = "id must be digits" });
        try
        {
            return await DetailsAsync(n, ct).ConfigureAwait(false) switch
            {
                null => Results.Json(new { error = "Couldn't reach Steam" }, statusCode: 502),
                { Found: false } => Results.Json(new { error = "Steam has no public item with this id" }, statusCode: 404),
                var d => Results.Json(new CountsAnswer(d.Value.Subscriptions, d.Value.Favorites)),
            };
        }
        catch (Exception e) when (e is not OperationCanceledException || !ct.IsCancellationRequested) { return Fail(e); }
    }

    // the most ids one /workshop/details takes: a whole favourites list in one ask (GetDetailsAsync splits it into Steam's
    // 1000-id requests); a bigger one is a caller's bug
    // Guard: scripts/test-workshop-social.sh § 6 "details: 2001 ids → 400"
    const int DetailsBatchMax = 2000;

    /// POST /workshop/details {ids} → {items: WallpaperResult[]} in the asked order: each item's details from the on-disk cache,
    /// the rest asked of Steam in one go (Helpers/WorkshopDetailsCache.cs). Ids Steam has no public item for, or that
    /// couldn't be asked (Steam unreachable), and unplayable items are left out. More than 2000 ids or a non-digit id → 400,
    /// nothing asked.
    /// Guard: scripts/test-workshop-social.sh § 6
    public static async Task<IResult> DetailsBatchAsync(List<string>? ids, CancellationToken ct)
    {
        ids ??= [];
        if (ids.Count > DetailsBatchMax) return Results.BadRequest(new { error = $"at most {DetailsBatchMax} ids" });
        if (!ids.All(WorkshopSubOps.ValidId)) return Results.BadRequest(new { error = "ids must be digits" });
        var got = await WorkshopDetailsCache.GetAsync(ids, ct).ConfigureAwait(false);
        return Results.Json(new DetailsAnswer(Scrapers.SteamWorkshopScraper.MapToResults(ids, got, allowScenes: true, allowPresets: true)));
    }

    /// GET /workshop/my-favorites?sync=none|open|check → {signedIn: false} without a usable sign-in (nothing sent), else
    /// {signedIn: true, version, loading: {done, total} | null, error, items}: the signed-in account's own cached favourites
    /// (Helpers/WorkshopFavorites.cs) that have details in the details cache, in the list's order, web / application left
    /// out, each with its creator's name only when this run already knows it. `open` (the page shows the list) starts the
    /// first load or the id diff, `check` (about once a minute while it stays shown) the count check, both in the
    /// background; the page follows them through the `workshop-favorites` event and re-reads with `none`.
    // Guard: scripts/test-workshop-social.sh § 7
    public static Task<IResult> MyFavoritesAsync(string? sync, CancellationToken ct)
    {
        sync ??= "none";
        if (sync is not ("none" or "open" or "check")) return Task.FromResult(Results.BadRequest(new { error = "sync must be none, open or check" }));
        var account = SteamCommunity.SignedInAccount();
        if (account == 0) return Task.FromResult(Results.Json(new SignedOutAnswer(false)));
        if (sync == "open") WorkshopFavorites.Sync(account);
        else if (sync == "check") WorkshopFavorites.Check(account);
        var v = WorkshopFavorites.Get(account);
        var details = new Dictionary<string, Scrapers.SteamWorkshopScraper.PublishedFileDetail>();
        foreach (var id in v.Ids)
            if (WorkshopDetailsCache.TryGet(id, out var d)) details[id] = d;
        var items = Scrapers.SteamWorkshopScraper.MapToResults(v.Ids, details, allowScenes: true, allowPresets: true, authorName: SteamCommunity.KnownName);
        return Task.FromResult(Results.Json(new FavoritesAnswer(true, v.Version, v.Loading, v.Error, items)));
    }

    public sealed record PresetBaseInfo(string BaseId, string? Title, string? Kind);

    // A Workshop preset's base: the item Steam lists as the preset's required one (its first child; a preset names one),
    // with the base's title and kind (`KindOf` its tags). null = not a preset, or one naming no base. Both asks go through
    // the details cache above (kept DetailsFreshFor, a failed ask not kept); Steam unreachable → HttpRequestException (502).
    // Guard: scripts/test-workshop-social.sh § 5
    public static async Task<PresetBaseInfo?> BaseOfAsync(string presetId, CancellationToken ct)
    {
        if (!ulong.TryParse(presetId, out var id)) return null;
        var preset = await DetailsAsync(id, ct).ConfigureAwait(false) ?? throw new HttpRequestException("Couldn't reach Steam");
        if (!preset.Found || !WorkshopTags.IsPreset(preset.Tags) || preset.Children is not [var baseId, ..]) return null;
        var b = await DetailsAsync(baseId, ct).ConfigureAwait(false) ?? throw new HttpRequestException("Couldn't reach Steam");
        return new(baseId.ToString(), b.Found ? b.Title : null, b.Found ? KindOf(b.Tags) : null);
    }

    // an item's kind from its Workshop tags: "preset" first (Steam tags a preset with its base's type too), then its type
    // tag lowercased (scene, video, web, application); null = no type tag
    internal static string? KindOf(IReadOnlyCollection<string> tags) =>
        WorkshopTags.IsPreset(tags) ? "preset"
        : new[] { "Scene", "Video", "Web", "Application" }.FirstOrDefault((t) => tags.Contains(t, StringComparer.OrdinalIgnoreCase))?.ToLowerInvariant();

    /// GET /workshop/base?id= → {baseId, title, kind, libraryPath}: a preset's base from Steam (title / kind null when Steam
    /// has no such public item), its library folder (Presets.BaseDirOf; null = not in the library). 404 = not a preset.
    public static async Task<IResult> BaseAsync(string? id, CancellationToken ct)
    {
        if (!WorkshopSubOps.ValidId(id)) return Results.BadRequest(new { error = "id must be digits" });
        try
        {
            if (await BaseOfAsync(id!, ct).ConfigureAwait(false) is not { } b)
                return Results.Json(new { error = "Steam lists no base for this item: it isn't a preset" }, statusCode: 404);
            return Results.Json(new BaseAnswer(b.BaseId, b.Title, b.Kind, Presets.BaseDirOf(b.BaseId)));
        }
        catch (Exception e) when (e is not OperationCanceledException || !ct.IsCancellationRequested) { return Fail(e); }
    }

    // how many of a scene's presets the sidebar's Presets row shows: its fan of thumbnails
    const int PresetsShown = 3;

    /// POST /workshop/presets {id, filter, sort} → {total, items}: how many Workshop presets name the scene `id` as their base
    /// and the first PresetsShown of them, as the presets list the row opens shows them (the same filter, its type replaced by
    /// Preset: WorkshopTags.ForPresets, and the list's sort), from one QueryFiles on the anonymous session (not the community
    /// site). Presets can't play (scene support off) → {total: 0, items: []}, nothing asked. 400 = a non-digit id; 502 = Steam
    /// unreachable. Guard: scripts/test-workshop-social.sh § 5 "presets of a scene: the count"
    public static async Task<IResult> PresetsOfAsync(string? id, Models.WorkshopFilter? filter, string? sort, CancellationToken ct)
    {
        if (!WorkshopSubOps.ValidId(id) || !ulong.TryParse(id, out var scene) || scene == 0) return Results.BadRequest(new { error = "id must be digits" });
        if (!SettingsService.Load().AllowScenes) return Results.Json(new PresetsAnswer(0, []));
        var plan = WorkshopTags.ForPresets(filter);
        if (plan.Empty) return Results.Json(new PresetsAnswer(0, []));
        try
        {
            var got = await SteamWorkshopDetails.QueryChildrenPageAsync(scene, plan, sort == "toprated" ? "toprated" : "lastupdated", 1, PresetsShown,
                TimeSpan.FromSeconds(10), ct).ConfigureAwait(false) ?? throw new HttpRequestException("Couldn't reach Steam");
            var byId = new Dictionary<string, Scrapers.SteamWorkshopScraper.PublishedFileDetail>();
            foreach (var d in got.Items) byId.TryAdd(d.Id, d);
            var items = Scrapers.SteamWorkshopScraper.MapToResults(got.Items.Select((d) => d.Id).Distinct().ToList(), byId, allowScenes: true, allowPresets: true);
            return Results.Json(new PresetsAnswer(got.Total, items));
        }
        catch (Exception e) when (e is not OperationCanceledException || !ct.IsCancellationRequested) { return Fail(e); }
    }

    /// GET /workshop/creator?id=&owner= → {steamId, name, avatar}; name / avatar null when the profile couldn't be read.
    public static async Task<IResult> CreatorAsync(string? id, string? owner, CancellationToken ct)
    {
        if (!WorkshopSubOps.ValidId(id)) return Results.BadRequest(new { error = "id must be digits" });
        try
        {
            var who = await OwnerAsync(id!, owner, ct).ConfigureAwait(false);
            if (who == null) return Results.Json(new { error = "The creator isn't known" }, statusCode: 404);
            var p = await SteamCommunity.ProfileAsync(who, ct).ConfigureAwait(false);
            return Results.Json(new SteamCommunity.Profile(who, p?.Name, p?.Avatar));
        }
        catch (Exception e) when (e is not OperationCanceledException || !ct.IsCancellationRequested) { return Fail(e); }
    }

    /// GET /workshop/author?q= → {steamId, name, avatar}: the filter column's Author field, resolved (Helpers/SteamAuthors.cs);
    /// name / avatar null when this run hasn't read them. 400 {error, reason} = what the field can't take (an unknown or
    /// shared name, not a profile link); 404 = no profile at that link; 429 Steam's cooldown; 502 Steam unreachable.
    // Guard: scripts/test-workshop-social.sh § 1c
    public static async Task<IResult> AuthorAsync(string? q, CancellationToken ct)
    {
        if (q is { Length: > 300 }) return Results.Json(new ErrorAnswer("Paste a profile link or ID", Reason: "bad"), statusCode: 400);
        try
        {
            var p = await SteamAuthors.ResolveAsync(q, ct).ConfigureAwait(false);
            return Results.Json(new SteamCommunity.Profile(p.SteamId, p.Name, p.Avatar));
        }
        catch (SteamAuthors.UnresolvedException e)
        { return Results.Json(new ErrorAnswer(e.Message, Reason: e.Reason), statusCode: e.Reason == "none" ? 404 : 400); }
        catch (Exception e) when (e is not OperationCanceledException || !ct.IsCancellationRequested) { return Fail(e); }
    }

    /// GET /workshop/favorite?id= → {signedIn, favorited (null = unknown)}
    public static async Task<IResult> FavoriteStateAsync(string? id, CancellationToken ct)
    {
        if (!WorkshopSubOps.ValidId(id)) return Results.BadRequest(new { error = "id must be digits" });
        try
        {
            var (signedIn, fav) = await SteamCommunity.FavoriteStateAsync(id!, ct).ConfigureAwait(false);
            return Results.Json(new FavoriteAnswer(signedIn, fav));
        }
        catch (Exception e) when (e is not OperationCanceledException || !ct.IsCancellationRequested) { return Fail(e); }
    }

    /// POST /workshop/favorite {workshopId, favorite} → {favorited}; the signed-in account's favourites cache follows at once.
    // Guard: scripts/test-workshop-social.sh § 7 "a star set in Liascape: first in the list at once …", "an unstar set in
    // Liascape: gone at once …"
    public static async Task<IResult> SetFavoriteAsync(string? id, bool favorite, CancellationToken ct)
    {
        if (!WorkshopSubOps.ValidId(id)) return Results.BadRequest(new { error = "workshopId must be digits" });
        try
        {
            var account = SteamCommunity.SignedInAccount();
            var favorited = await SteamCommunity.SetFavoriteAsync(id!, favorite, ct).ConfigureAwait(false);
            // only into the list of the account it was sent as: a sign-in switched meanwhile gets nothing
            if (account != 0 && SteamCommunity.SignedInAccount() == account) WorkshopFavorites.Apply(account, id!, favorited);
            return Results.Json(new FavoriteSetAnswer(favorited));
        }
        catch (Exception e) when (e is not OperationCanceledException || !ct.IsCancellationRequested) { return Fail(e); }
    }

    /// GET /workshop/comments?id=&owner=&start=&count= → {signedIn, total, start, comments: [{id, author, authorId, avatar, time, text}]}
    public static async Task<IResult> CommentsAsync(string? id, string? owner, int start, int count, CancellationToken ct)
    {
        if (!WorkshopSubOps.ValidId(id)) return Results.BadRequest(new { error = "id must be digits" });
        try
        {
            var who = await OwnerAsync(id!, owner, ct).ConfigureAwait(false);
            if (who == null) return Results.Json(new { error = "Steam didn't say who made this item" }, statusCode: 404);
            var page = await SteamCommunity.CommentsAsync(who, id!, start, count <= 0 ? 10 : count, ct).ConfigureAwait(false);
            return Results.Json(new CommentsAnswer(SteamCommunity.HasSignIn(), who, page.Total, page.Start, page.Comments));
        }
        catch (Exception e) when (e is not OperationCanceledException || !ct.IsCancellationRequested) { return Fail(e); }
    }

    /// POST /workshop/comment {workshopId, owner, text, count} → the thread's first page, the new comment on top
    public static async Task<IResult> PostCommentAsync(string? id, string? owner, string? text, int count, CancellationToken ct)
    {
        if (!WorkshopSubOps.ValidId(id)) return Results.BadRequest(new { error = "workshopId must be digits" });
        try
        {
            var who = await OwnerAsync(id!, owner, ct).ConfigureAwait(false);
            if (who == null) return Results.Json(new { error = "Steam didn't say who made this item" }, statusCode: 404);
            var page = await SteamCommunity.PostCommentAsync(who, id!, text ?? "", count <= 0 ? 10 : count, ct).ConfigureAwait(false);
            return Results.Json(new CommentsAnswer(true, who, page.Total, page.Start, page.Comments));
        }
        catch (Exception e) when (e is not OperationCanceledException || !ct.IsCancellationRequested) { return Fail(e); }
    }
}
