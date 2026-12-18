using System.Collections.Generic;
using System.Threading.Tasks;
using Liascape.Models;

namespace Liascape.Services;

// A Browse source that is a wallpaper website read from its pages (Scrapers/: MotionBgsSource, MoewallsSource,
// DesktophutSource): it searches, pages, has no sort or tag filter, and under a hermetic test answers /browse from
// LIASCAPE_WEB_SOURCES_FIXTURE (Services/WebSourcesFixture.cs) instead of the site. Its downloads land in its own library
// folder (`Library`). `Label` is the site's own spelling, as the import dialog names it; `Links` the address of one
// wallpaper's page there, which an import from a link recognises (Helpers/LinkImport.cs).
public abstract class WebSource(string name, string library, string label, PageLinks links) : IBrowseSource
{
    public string Name => name;
    public string? Library => library;
    public string Label => label;
    public PageLinks Links => links;

    public Task<List<WallpaperResult>> PageAsync(int page, string? query) =>
        WebSourcesFixture.Page(this, page, query) is { } stub ? Task.FromResult(stub)
        : !string.IsNullOrWhiteSpace(query) ? SearchAsync(query, page)
        : GetLatestAsync(page);

    public abstract Task<List<WallpaperResult>> GetLatestAsync(int page);
    public abstract Task<List<WallpaperResult>> SearchAsync(string query, int page);
    public abstract Task<WallpaperDetail> GetDetailAsync(WallpaperResult result);
}

// One wallpaper's page address on a site, in the exact form the source's Browse cards use (a downloaded item's source id is
// that address, which de-duplicates it): `Host` without www., `Site` the cards' prefix (scheme + host), `Segments` the
// page's path segments (1: /<slug>; 2: /<category>/<slug>/), `Slash` a trailing slash, `Files` the first segment of the
// site's own download links (motionbgs' /dl/4k/18), which are files, not pages; null = none.
public sealed record PageLinks(string Host, string Site, int Segments, bool Slash = false, string? Files = null);
