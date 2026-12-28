using System.Collections.Generic;
using System.Threading;
using System.Threading.Tasks;
using Liascape.Models;

namespace Liascape.Services;

// One of Browse's sources, a row of its Sources section in the UI (BrowseSources.All, in that order): everything the API asks of a source
// goes through this, never a check of which source it is. GET /sources lists each one's name and traits; POST /browse
// configures it (Configure) and asks for a page (PageAsync); POST /detail and /download ask for one result's detail, the
// result posted back exactly as /browse returned it, and a download lands in the source's `Library`.
// Guard: scraper-selftest "sources: …"
public interface IBrowseSource
{
    // its row's label, and the source's key in LIASCAPE_WEB_SOURCES_FIXTURE and a link import's Source
    string Name { get; }
    bool SupportsSearch => true;
    bool SupportsPagination => true; // false: the first page holds everything, the UI asks for no more
    bool SupportsSorting => false; // the UI's sort menu (WallpaperEngineService.SortIndex)
    bool SupportsTagFilter => false; // the Workshop's tag filter column, sent back as /browse's filter
    bool SupportsLocalFilter => false; // the UI filters this source's list itself (no query to the source)
    // it lists its own popular order for Browse's Popular (Models/BrowseSort.cs; the Workshop's trend, Wallhaven's toplist): the
    // sort menu offers Newest and Popular for it alone too; one without lists the same either way
    bool SupportsPopular => false;
    int PageSizeHint => 30; // the placeholder cards the UI shows while a page loads

    // whether the UI offers it under these settings: Settings' switch for it and its own condition, both. Sealed, so a
    // source's own condition (ReadyWith) can never leave the switch out.
    sealed bool AvailableWith(AppSettings s) => SwitchedOn(s) && ReadyWith(s);
    // Settings' switch when the user never flipped it: on for a source that needs no setup; a source that does (a key of the
    // user's own) starts off
    bool OnByDefault => true;
    // Settings' switch (AppSettings.SourcesOn, by Name; none saved = OnByDefault)
    sealed bool SwitchedOn(AppSettings s) => s.SourcesOn.TryGetValue(Name, out var on) ? on : OnByDefault;
    // the source's own condition, switch apart (the WE folder only while its wallpapers don't import by themselves)
    bool ReadyWith(AppSettings s) => true;

    // the library folder (LibraryStore's source name) its downloads land in; null = the download takes the result's own way
    // (a Workshop item through the download mode, a local folder's item linked or copied from disk)
    string? Library => null;

    // the live settings, and a /browse's filter and list, before every /browse and /detail (SettingsService.Load() per request:
    // a source never keeps settings of its own)
    void Configure(SourceAsk ask) { }

    // a /browse's page: a search when the user typed one and the source searches, else its latest. `ct`: the page that asked
    // left (a new tick, a search, Refresh), so the source stops its fetch, gives back a turn it waits for (Wallhaven's
    // limiter, SteamGate) and throws OperationCanceledException; a fetch another request waits for too goes on for that one.
    // Guard: scraper-selftest "left: …", scripts/test-browse-stream.sh § left
    Task<List<WallpaperResult>> PageAsync(int page, string? query, CancellationToken ct = default) =>
        !string.IsNullOrWhiteSpace(query) && SupportsSearch ? SearchAsync(query, page, ct) : GetLatestAsync(page, ct);

    Task<List<WallpaperResult>> GetLatestAsync(int page, CancellationToken ct = default); // page counts from 1
    Task<List<WallpaperResult>> SearchAsync(string query, int page, CancellationToken ct = default);
    // what the sidebar previews and a download fetches; throws when the item's page lacks it
    Task<WallpaperDetail> GetDetailAsync(WallpaperResult result);
    // what /download (and an import from a link) fetches: the detail, unless the source reads more for a download than for a
    // look (Wallhaven: the uploader and tags, an API call it spends on the download alone)
    // Guard: scraper-selftest "wallhaven sidebar look at a Browse card, no call", "wallhaven download: …"
    Task<WallpaperDetail> GetDownloadDetailAsync(WallpaperResult result) => GetDetailAsync(result);
}

// What a source is configured from. `Filter` and `List` are a /browse's (Models/WorkshopFilter.cs, Models/WorkshopList.cs):
// a null filter keeps the last one; `Browse` false (a /detail) leaves the list as the last /browse set it, true with no list
// is the whole Workshop again.
// `Sort` is Browse's one sort menu over every source (Models/BrowseSort.cs): a source that sorts on its own side reads it,
// the rest ignore it; null = Newest.
public sealed record SourceAsk(AppSettings Settings, WorkshopFilter? Filter = null, WorkshopList? List = null, bool Browse = true,
    BrowseSort? Sort = null);
