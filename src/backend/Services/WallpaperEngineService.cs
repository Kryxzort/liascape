using System.Collections.Generic;
using System.Threading;
using System.Threading.Tasks;
using Liascape.Models;
using Liascape.Scrapers;

namespace Liascape.Services;

// The "Wallpaper Engine (Local)" Browse source: the Workshop folder's items already on disk (WallpaperEngineScraper), one
// page of them, sortable, filtered by the UI itself. Every /browse and /detail sets the folder and what may be listed from
// the live settings (Configure). A detail is the card itself: its file or folder is what a download imports. Hidden while
// the WE auto-import is on: its items are the library's (a subscribed one's Delete is Unsubscribe).
public sealed class WallpaperEngineService : IBrowseSource
{
    public string WorkshopPath { get; set; } = "";
    public bool AllowScenes { get; set; }
    // presets list as their own cards: scene support on (Configure), as the Workshop's AllowPresets
    public bool AllowPresets { get; set; }
    public int SortIndex { get; set; } // WallpaperEngineScraper.ListAsync's sortIndex

    public string Name => "Wallpaper Engine (Local)";
    // the first page is the whole folder (the UI asks for no other)
    public bool SupportsPagination => false;
    public bool SupportsSorting => true;
    // filtered from each item's project.json tags (no Workshop query)
    public bool SupportsLocalFilter => true;

    public bool ReadyWith(AppSettings s) => !s.AutoAddWeWallpapersToLibrary;

    public void Configure(SourceAsk ask)
    {
        WorkshopPath = ask.Settings.WorkshopFolder;
        AllowScenes = ask.Settings.AllowScenes;
        AllowPresets = ask.Settings.AllowScenes;
    }

    public Task<List<WallpaperResult>> GetLatestAsync(int page, CancellationToken ct = default) => ListAsync(null, ct);
    public Task<List<WallpaperResult>> SearchAsync(string query, int page, CancellationToken ct = default) => ListAsync(query, ct);

    private Task<List<WallpaperResult>> ListAsync(string? query, CancellationToken ct) =>
        WallpaperEngineScraper.ListAsync(WorkshopPath, AllowScenes, AllowPresets, query, SortIndex, ct);

    public Task<WallpaperDetail> GetDetailAsync(WallpaperResult result) => Task.FromResult(new WallpaperDetail
    {
        Title = result.Title,
        PreviewUrl = result.ThumbnailUrl,
        DownloadUrl = result.PageUrl,
        IsScene = result.IsScene,
        WorkshopId = result.WorkshopId,
    });
}
