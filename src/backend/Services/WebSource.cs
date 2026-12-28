using System.Collections.Generic;
using System.Threading;
using System.Threading.Tasks;
using Liascape.Models;

namespace Liascape.Services;

// A Browse source that is a wallpaper website, read from its pages or its public API (Scrapers/: MotionBgsSource,
// MoewallsSource, DesktophutSource, WallhavenSource): it searches, pages, has no sort or tag filter, and under a hermetic
// test answers /browse from LIASCAPE_WEB_SOURCES_FIXTURE (Services/WebSourcesFixture.cs) instead of the site. Its downloads
// land in its own library folder (`Library`). `Label` is the site's own spelling, as the import dialog names it; `Links` the address of one
// wallpaper's page there, which an import from a link recognises (Helpers/LinkImport.cs).
public abstract class WebSource(string name, string library, string label, PageLinks links) : IBrowseSource
{
    public string Name => name;
    public string? Library => library;
    public string Label => label;
    public PageLinks Links => links;
    // what an import from a link shows for one of its pages before anything is fetched: the kind of wallpaper it holds
    // (video, or a still's "image") and a title from its address
    // Guard: scraper-selftest "link: what each link names", scripts/test-item-actions.sh § link "a Wallhaven page …"
    public virtual string LinkMedia => "video";
    public virtual string LinkTitle(string pageUrl) => Helpers.LinkImport.SlugTitle(pageUrl);

    public Task<List<WallpaperResult>> PageAsync(int page, string? query, CancellationToken ct = default) =>
        WebSourcesFixture.Page(this, page, query, ct) is { } stub ? stub
        : !string.IsNullOrWhiteSpace(query) ? SearchAsync(query, page, ct)
        : GetLatestAsync(page, ct);

    public abstract Task<List<WallpaperResult>> GetLatestAsync(int page, CancellationToken ct = default);
    public abstract Task<List<WallpaperResult>> SearchAsync(string query, int page, CancellationToken ct = default);
    public abstract Task<WallpaperDetail> GetDetailAsync(WallpaperResult result);
}

// One wallpaper's page address on a site, in the exact form the source's Browse cards use (a downloaded item's source id is
// that address, which de-duplicates it): `Host` without www., `Site` the cards' prefix (scheme + host), `Segments` the
// page's path segments (1: /<slug>; 2: /<category>/<slug>/), `Slash` a trailing slash, `Files` the first segment of the
// site's own download links (motionbgs' /dl/4k/18), which are files, not pages; null = none. `First`: the first segment every
// wallpaper's page starts with (Wallhaven's /w/<id>), null = any.
public sealed record PageLinks(string Host, string Site, int Segments, bool Slash = false, string? Files = null, string? First = null);
